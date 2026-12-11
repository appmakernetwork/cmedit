{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Core buffer editing: selection, scrolling, wrap geometry,
-- movement, undo, the editing primitives, line operations, comment
-- toggling, bracket matching, save-time fixups, word completion and
-- the file-property (EOL/BOM/status-bar) logic.
module Cmedit.EditorEdit where


import Data.Char (isAlpha, isAlphaNum, isSpace, isDigit)
import Data.Foldable (toList)
import Data.List (findIndex, intercalate, isPrefixOf, isSuffixOf, sortBy)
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
import Cmedit.TextBuffer
import Cmedit.Width (colToDisplay, displayToCol, strCells, textCells, wrapLine)
import Cmedit.ProseStrip
  ( ProseMetrics(..), ProseVisualRow(..), inFenceAt, isMarkdownPath
  , proseLineHeight, proseLineKind, proseVisualColToX, proseVisualRowForCol
  , proseVisualXToCol )
import Cmedit.ConfigFile
  ( Config(..), ThemeName(..), PageViewMode(..), PageFit(..), PageDrag(..), FolderSort(..), FolderLayout(..), defaultConfig, RecentEntry(..)
  , maxRecentEntries, maxHistoryEntries, KeySpec(..) )
import Cmedit.Menu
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
import Cmedit.Clipboard (CopyOutcome(..))
import Cmedit.VecView (VecDoc(..), svgSizeLabel)
import Cmedit.Image (Image(..), ImgMode(..), renderImage, viewFit)
import Cmedit.Syntax (HlCache, CommentSyntax(..), langComment, langForPath)
import Cmedit.Lint (Linter(..), Severity(..), Diag(..), LintAvail, linters, linterById)

import Cmedit.History (pushHist)
import Cmedit.Pager (PagerDoc(..))
import qualified Cmedit.Pager as Pg
import qualified Cmedit.Rtf as Rtf
import Cmedit.DirView (DirView(..), DirEntry(..))
import qualified Cmedit.DirView as DV
import Cmedit.Icons (iconLabel)
import qualified Cmedit.Xlsx as Xlsx
import qualified Cmedit.Pdf as Pdf
import Cmedit.EditorState
import Cmedit.ImageEdit (AnnoDoc(..), AnnoPrefs(..), Tool(..))


------------------------------------------------------------------------------
-- Selection helpers

-- | The current selection range (normalised), if any non-empty selection.
getSelection :: Editor -> Maybe (Pos, Pos)
getSelection ed = case edSelAnchor ed of
  Nothing -> Nothing
  Just a
    | a == edCursor ed -> Nothing
    | posLE a (edCursor ed) -> Just (a, edCursor ed)
    | otherwise             -> Just (edCursor ed, a)

hasSelection :: Editor -> Bool
hasSelection = isJust . getSelection

clearSel :: Editor -> Editor
clearSel ed = ed { edSelAnchor = Nothing }

------------------------------------------------------------------------------
-- Scrolling

ensureVisible :: Editor -> Editor
ensureVisible ed
  | Just pm <- proseMetricsFor ed, Just g <- textGfxGeom ed = ensureVisibleProse g pm ed
  | edWordWrap ed = ensureVisibleWrap ed
ensureVisible ed =
  let th = textVisHeight ed
      tw = textVisWidth ed
      Pos l c = edCursor ed
      top0 = edTop ed
      top1 | l < top0          = l
           | l >= top0 + th    = l - th + 1
           | otherwise         = top0
      dcol = colToDisplay (tabWidthOf ed) c (getLine' l (edBuffer ed))
      left0 = edLeft ed
      left1 | dcol < left0      = dcol
            | dcol >= left0 + tw = dcol - tw + 1
            | otherwise         = left0
      spx' = if top1 /= top0 then 0 else edScrollPx ed
  in ed { edTop = max 0 top1, edLeft = max 0 left1, edScrollPx = spx' }

curDisplayCol :: Editor -> Int
curDisplayCol ed
  | edWordWrap ed =
      let Pos l c = edCursor ed
          segs = lineSegs ed l
          (s, _) = segs !! segIndexOf segs c
          line = getLine' l (edBuffer ed)
      in colToDisplay (tabWidthOf ed) c line - colToDisplay (tabWidthOf ed) s line
  | otherwise =
      colToDisplay (tabWidthOf ed) (posCol (edCursor ed)) (currentLine ed)

------------------------------------------------------------------------------
-- Word wrap geometry (used only when edWordWrap is on)

-- Wrapped segments (startCol, endCol) of buffer line @li@.
lineSegs :: Editor -> Int -> [(Int, Int)]
lineSegs ed li =
  wrapLine (tabWidthOf ed) (max 1 (textVisWidth ed)) (getLine' li (edBuffer ed))

-- Index of the segment containing character column @c@.
segIndexOf :: [(Int, Int)] -> Int -> Int
segIndexOf segs c = go 0 segs
  where
    go _ [] = max 0 (length segs - 1)
    go i ((_, e) : rest)
      | c < e     = i
      | null rest = i
      | otherwise = go (i + 1) rest

-- Position within a segment closest to the desired visual column @want@.
posInSeg :: Editor -> Int -> (Int, Int) -> Int -> Pos
posInSeg ed li (s, e) want =
  let line = getLine' li (edBuffer ed)
      tabw = tabWidthOf ed
      absDisp = colToDisplay tabw s line + want
      c = displayToCol tabw absDisp line
  in Pos li (max s (min e c))

-- One visual-row step up (dir<0) or down (dir>0).
visualStep :: Int -> Int -> Editor -> Pos
visualStep dir want ed
  | Just pm <- proseMetricsFor ed, Just g <- textGfxGeom ed =
      let buf   = edBuffer ed
          isMd  = isMarkdownPath (edPath ed)
          Pos l c = edCursor ed
          vrows = proseLineVisualRows ed pm isMd l (isMd && inFenceAt buf l)
          i     = proseVisualRowForCol vrows c
          curVr = case drop i vrows of { (r : _) -> r; [] -> head vrows }
          -- Preserve approximate pixel X from desired column or current visual X
          wantX = max (pvrOriginX curVr)
                    (fromIntegral (pmGutterW pm + pmPadX pm + want * max 1 (tggCw g)))
          pickRow li vr = Pos li (proseVisualXToCol vr wantX)
      in if dir > 0
           then if i < length vrows - 1
                  then pickRow l (vrows !! (i + 1))
                  else if l < lineCount buf - 1
                         then let vrs' = proseLineVisualRows ed pm isMd (l + 1) (isMd && inFenceAt buf (l + 1))
                              in pickRow (l + 1) (head vrs')
                         else edCursor ed
           else if i > 0
                  then pickRow l (vrows !! (i - 1))
                  else if l > 0
                         then let vrs' = proseLineVisualRows ed pm isMd (l - 1) (isMd && inFenceAt buf (l - 1))
                              in pickRow (l - 1) (last vrs')
                         else edCursor ed
visualStep dir want ed =
  let buf = edBuffer ed
      Pos l c = edCursor ed
      segs = lineSegs ed l
      i = segIndexOf segs c
  in if dir > 0
       then if i < length segs - 1
              then posInSeg ed l (segs !! (i + 1)) want
              else if l < lineCount buf - 1
                     then posInSeg ed (l + 1) (head (lineSegs ed (l + 1))) want
                     else edCursor ed
       else if i > 0
              then posInSeg ed l (segs !! (i - 1)) want
              else if l > 0
                     then let segs' = lineSegs ed (l - 1) in posInSeg ed (l - 1) (last segs') want
                     else edCursor ed

moveVisual :: Bool -> Int -> Editor -> Editor
moveVisual extend delta ed =
  let want = edDesiredCol ed
      go 0 e = e
      go k e = go (k - 1) (e { edCursor = clampPos (visualStep (signum delta) want e) (edBuffer e) })
      ed1 = go (abs delta) ed
  in moveTo extend (edCursor ed1) ed

-- Number of visual rows between the top of line @top@ and the cursor's row.
visualOffset :: Editor -> Int -> Pos -> Int
visualOffset ed top (Pos l c) =
  sum [ length (lineSegs ed li) | li <- [top .. l - 1] ]
    + segIndexOf (lineSegs ed l) c

ensureVisibleWrap :: Editor -> Editor
ensureVisibleWrap ed =
  let th = textVisHeight ed
      Pos l c = edCursor ed
      t0 = max 0 (min (edTop ed) l)
      -- Smallest top that keeps the cursor within @th@ visual rows, found by
      -- walking BACKWARD from the cursor accumulating wrapped line heights —
      -- at most a screenful of lines, however far the cursor jumped. (Stepping
      -- the top forward one row at a time, re-measuring the whole span each
      -- step, made Ctrl+End / go-to-line O(distance²) — minutes on a large
      -- wrapped file.)
      back t acc
        | t <= 0 = 0
        | otherwise =
            let h = length (lineSegs ed (t - 1))
            in if acc + h < th then back (t - 1) (acc + h) else t
      tStar = back l (segIndexOf (lineSegs ed l) c)
      top' = max t0 tStar
  in ed { edTop = top', edLeft = 0, edScrollPx = if top' /= edTop ed then 0 else edScrollPx ed }

-- | Variable-height + proportional-wrap + horizontal-scroll visibility for
-- Prose View (plan 0049 Phase 3). Uses a backward scan bounded by one viewport
-- height so jumping across large documents stays O(screenful).
ensureVisibleProse :: TextGfxGeom -> ProseMetrics -> Editor -> Editor
ensureVisibleProse g pm ed =
  let buf      = edBuffer ed
      isMd     = isMarkdownPath (edPath ed)
      vpH      = max 1 (tggVpHPx g)
      Pos l c  = edCursor ed
      top0     = max 0 (edTop ed)
      spx0     = max 0 (edScrollPx ed)
      curInF   = isMd && inFenceAt buf l
      curKind  = proseLineKind isMd curInF (getLine' l buf)
      curRowH  = proseLineHeight pm curKind
      curVRows = proseLineVisualRows ed pm isMd l curInF
      curVrIdx = proseVisualRowForCol curVRows c
      curRowTop = curVrIdx * curRowH
      curRowBot = (curVrIdx + 1) * curRowH
      lineH li = proseLineTotalHeight ed pm isMd li (isMd && inFenceAt buf li)
      fitsCurrent t acc
        | t <= top0        = acc - spx0 <= vpH
        | acc - spx0 > vpH = False
        | otherwise        = fitsCurrent (t - 1) (acc + lineH (t - 1))
      back t acc
        | t <= 0    = (0, max 0 (acc - vpH))
        | otherwise =
            let hPrev = lineH (t - 1)
            in if acc + hPrev <= vpH
                 then back (t - 1) (acc + hPrev)
                 else (t, max 0 (acc - vpH))
      (top1, spx1)
        | l < top0                       = (l, curRowTop)
        | l == top0 && curRowTop < spx0  = (top0, curRowTop)
        | fitsCurrent l curRowBot        = (top0, spx0)
        | otherwise                      = back l curRowBot
      left1
        | edWordWrap ed = 0
        | otherwise =
            let gCw     = max 1 (tggCw g)
                vr      = case curVRows of { (r : _) -> r; [] -> error "ensureVisibleProse: empty" }
                cxText  = proseVisualColToX vr c - fromIntegral (pmGutterW pm)
                pad     = fromIntegral (pmPadX pm) :: Double
                availW  = max (2 * gCw) (pmStripW pm - pmGutterW pm - pmPadX pm)
                scrollX = edLeft ed * gCw
            in if cxText < fromIntegral scrollX + pad
                 then max 0 (floor (cxText - pad) `div` gCw)
                 else if cxText > fromIntegral (scrollX + availW)
                   then max 0 ((ceiling cxText - availW + gCw - 1) `div` gCw)
                   else edLeft ed
  in ed { edTop = max 0 top1, edLeft = max 0 left1, edScrollPx = max 0 spx1 }

------------------------------------------------------------------------------
-- Cursor movement

moveTo :: Bool -> Pos -> Editor -> Editor
moveTo extend newPos ed =
  let anchor = if extend
                 then Just (fromMaybe (edCursor ed) (edSelAnchor ed))
                 else Nothing
      cur = clampPos newPos (edBuffer ed)
      -- A selection extended back onto its own anchor is no selection. Keep
      -- the anchor and 'getSelection' agrees there is none, so nothing clears
      -- it; the next character typed then moves the cursor off it and the
      -- stale anchor comes alive as a selection over what was just typed,
      -- which the keystroke after that replaces.
      anchor' = if anchor == Just cur then Nothing else anchor
  in ensureVisible ed { edCursor = cur, edSelAnchor = anchor', edLastEdit = EKNone }

moveHoriz :: Bool -> (Editor -> Pos) -> Editor -> Editor
moveHoriz extend f ed =
  let ed' = moveTo extend (f ed) ed
  in ed' { edDesiredCol = curDisplayCol ed' }

moveVert :: Bool -> Int -> Editor -> Editor
moveVert extend delta ed
  | edWordWrap ed = moveVisual extend delta ed
  | otherwise =
      let buf = edBuffer ed
          Pos l _ = edCursor ed
          l' = max 0 (min (lineCount buf - 1) (l + delta))
          col = displayToCol (tabWidthOf ed) (edDesiredCol ed) (getLine' l' buf)
      in moveTo extend (Pos l' col) ed

------------------------------------------------------------------------------
-- Undo / redo

maxUndo :: Int
maxUndo = 1000

snapshot :: Editor -> UndoState
snapshot ed = UndoState (edBuffer ed) (edCursor ed) (edSelAnchor ed) False

-- Does a buffer differ from the last saved/loaded content? The O(1) size
-- checks (line count, then the buffer's carried character count) short-circuit
-- nearly every edit; the element-wise comparison only runs when the buffer is
-- exactly the saved size — the only case where it could have returned to
-- unmodified — and is itself pointer-accelerated per line, so typing back to
-- the original content clears the flag without a full content diff.
bufModified :: Editor -> Buffer -> Bool
bufModified ed buf =
  let saved = edSavedBuffer ed
  in lineCount buf /= lineCount saved
       || bufChars buf /= bufChars saved
       || buf /= saved

-- Begin an edit of the given kind, pushing an undo checkpoint unless it can be
-- coalesced with the previous edit of the same kind.
beginEdit :: EditKind -> Editor -> Editor
beginEdit kind ed
  | coalesces && kind == edLastEdit ed = ed { edRedo = Seq.empty }
  | otherwise = ed { edUndo = pushHist maxUndo (snapshot ed) (edUndo ed)
                   , edRedo = Seq.empty
                   , edLastEdit = kind }
  where coalesces = kind == EKType || kind == EKDelete || kind == EKMoveLine

undo :: Editor -> Editor
undo ed = case Seq.viewl (edUndo ed) of
  Seq.EmptyL -> ed { edStatus = "Nothing to undo" }
  (u Seq.:< us) ->
    ensureVisible ed
      { edUndo = us
      -- The step that redoes a reload is the reload's own copy of the file:
      -- it keeps the marker, so a later reload still finds and drops it.
      , edRedo = pushHist maxUndo ((snapshot ed) { usReload = usReload u }) (edRedo ed)
      , edBuffer = usBuffer u
      , edCursor = clampPos (usCursor u) (usBuffer u)
      , edSelAnchor = usAnchor u
      , edLastEdit = EKNone
      , edModified = metaModified ed || bufModified ed (usBuffer u)
      , edStatus = ""
      , edEditSeq = edEditSeq ed + 1, edDocSeq = edDocSeq ed + 1
      }

redo :: Editor -> Editor
redo ed = case Seq.viewl (edRedo ed) of
  Seq.EmptyL -> ed { edStatus = "Nothing to redo" }
  (u Seq.:< us) ->
    ensureVisible ed
      { edRedo = us
      , edUndo = pushHist maxUndo ((snapshot ed) { usReload = usReload u }) (edUndo ed)
      , edBuffer = usBuffer u
      , edCursor = clampPos (usCursor u) (usBuffer u)
      , edSelAnchor = usAnchor u
      , edLastEdit = EKNone
      , edModified = metaModified ed || bufModified ed (usBuffer u)
      , edStatus = ""
      , edEditSeq = edEditSeq ed + 1, edDocSeq = edDocSeq ed + 1
      }

------------------------------------------------------------------------------
-- Editing primitives

-- Remove the current selection (if any). Does not push undo itself.
removeSelection :: Editor -> Editor
removeSelection ed = case getSelection ed of
  -- (an anchor sitting on the cursor is not a selection, but left in place it
  -- becomes one as soon as the edit that follows moves the cursor; see 'moveTo')
  Nothing -> if isJust (edSelAnchor ed) then ed { edSelAnchor = Nothing } else ed
  Just (a, b) ->
    let (buf', cur') = deleteRange a b (edBuffer ed)
    in ed { edBuffer = buf', edCursor = cur', edSelAnchor = Nothing }

-- Does the file's save form differ from disk in ways the buffer text can't
-- show — a switched line ending or a toggled BOM? Composed into every
-- modified-flag computation so "undo back to the original text" cannot clear
-- the flag while an EOL/BOM change is still pending.
metaModified :: Editor -> Bool
metaModified ed = edLineEnding ed /= edSavedEol ed || edEncoding ed /= edSavedEnc ed

-- Two counters, deliberately: 'edEditSeq' is global (it fingerprints "some
-- buffer changed" for the lint debounce), while 'edDocSeq' belongs to the
-- active document alone and is what the crash-recovery journal compares
-- against. A global counter cannot answer "is *this* document's journal
-- stale?" — typing in one file would advance it for every other open file and
-- rewrite all of their journals.
afterEdit :: Editor -> Editor
afterEdit ed =
  ensureVisible ed { edModified = metaModified ed || bufModified ed (edBuffer ed), edStatus = ""
                   , edEditSeq = edEditSeq ed + 1, edDocSeq = edDocSeq ed + 1 }

typeChar :: Char -> Editor -> Editor
typeChar ch ed0
  | edReadOnly ed0 = ed0 { edStatus = "File is read-only" }
  | otherwise =
      let kind = if hasSelection ed0 then EKOther else EKType
          ed1  = removeSelection (beginEdit kind ed0)
          Pos l c = edCursor ed1
          overwrite = edOverwrite ed1 && not (hasSelection ed0) && c < lineLen l (edBuffer ed1)
          (buf', cur')
            | overwrite = overwriteChar (edCursor ed1) ch (edBuffer ed1)
            | otherwise = insertChar (edCursor ed1) ch (edBuffer ed1)
          ed2 = ed1 { edBuffer = buf', edCursor = cur' }
      in setDesired (afterEdit ed2)

insertRaw :: Text -> Editor -> Editor
insertRaw txt ed1 =
  let (buf', cur') = insertText (edCursor ed1) txt (edBuffer ed1)
  in ed1 { edBuffer = buf', edCursor = cur' }

setDesired :: Editor -> Editor
setDesired ed = ed { edDesiredCol = curDisplayCol ed }

newline :: Editor -> Editor
newline ed0
  | edReadOnly ed0 = ed0 { edStatus = "File is read-only" }
  | otherwise =
      let ed1 = removeSelection (beginEdit EKOther ed0)
          indent = if cfgAutoIndent (edConfig ed1)
                     then T.takeWhile isSpace (getLine' (posLine (edCursor ed1)) (edBuffer ed1))
                     else ""
          (buf', cur') = splitLineAt (edCursor ed1) (edBuffer ed1)
          ed2 = ed1 { edBuffer = buf', edCursor = cur' }
          ed3 = if T.null indent then ed2 else insertRaw indent ed2
      in setDesired (afterEdit ed3)

insertTab :: Editor -> Editor
insertTab ed0
  | edReadOnly ed0 = ed0 { edStatus = "File is read-only" }
  | hasSelection ed0 = indentSelection ed0
  | cfgTabsToSpaces (edConfig ed0) =
      let dcol = curDisplayCol ed0
          tw   = tabWidthOf ed0
          n    = tw - (dcol `mod` tw)
      in foldr (\_ e -> typeChar ' ' e) ed0 (replicate n ())
  | otherwise = typeChar '\t' ed0

-- Indent every line touched by the selection by one tab stop.
indentSelection :: Editor -> Editor
indentSelection ed0 = case getSelection ed0 of
  Nothing -> ed0
  Just (a, b) ->
    let ed1 = beginEdit EKOther ed0
        tw  = tabWidthOf ed1
        pad = if cfgTabsToSpaces (edConfig ed1) then T.replicate tw " " else "\t"
        shift = T.length pad
        ls  = [posLine a .. posLine b]
        buf' = foldl (\bf li -> fst (insertText (Pos li 0) pad bf)) (edBuffer ed1) ls
        adj (Pos l col) = Pos l (col + shift)
    in afterEdit ed1
         { edBuffer = buf'
         , edCursor = adj (edCursor ed1)
         , edSelAnchor = fmap adj (edSelAnchor ed1)
         }

backspace :: Editor -> Editor
backspace ed0
  | edReadOnly ed0 = ed0 { edStatus = "File is read-only" }
  | hasSelection ed0 = setDesired (afterEdit (removeSelection (beginEdit EKOther ed0)))
  | otherwise =
      let ed1 = beginEdit EKDelete ed0
          (buf', cur') = deleteBackward (edCursor ed1) (edBuffer ed1)
          ed2 = ed1 { edBuffer = buf', edCursor = cur' }
      in setDesired (afterEdit ed2)

deleteForwardOrSel :: Editor -> Editor
deleteForwardOrSel ed0
  | edReadOnly ed0 = ed0 { edStatus = "File is read-only" }
  | hasSelection ed0 = setDesired (afterEdit (removeSelection (beginEdit EKOther ed0)))
  | otherwise =
      let ed1 = beginEdit EKDelete ed0
          (buf', cur') = deleteForward (edCursor ed1) (edBuffer ed1)
          ed2 = ed1 { edBuffer = buf', edCursor = cur' }
      in setDesired (afterEdit ed2)

deleteWordLeft :: Editor -> Editor
deleteWordLeft ed0
  | edReadOnly ed0 = ed0
  | hasSelection ed0 = backspace ed0
  | otherwise =
      let ed1 = beginEdit EKOther ed0
          target = wordLeft (edCursor ed1) (edBuffer ed1)
          (buf', cur') = deleteRange target (edCursor ed1) (edBuffer ed1)
      in setDesired (afterEdit ed1 { edBuffer = buf', edCursor = cur' })

deleteWordRight :: Editor -> Editor
deleteWordRight ed0
  | edReadOnly ed0 = ed0
  | hasSelection ed0 = deleteForwardOrSel ed0
  | otherwise =
      let ed1 = beginEdit EKOther ed0
          target = wordRight (edCursor ed1) (edBuffer ed1)
          (buf', cur') = deleteRange (edCursor ed1) target (edBuffer ed1)
      in setDesired (afterEdit ed1 { edBuffer = buf', edCursor = cur' })

------------------------------------------------------------------------------
-- Clipboard actions

-- The clipboard outlives the document it was copied from, so a single-line
-- selection (a 'textInRange' slice) would otherwise pin the whole file's byte
-- array for the rest of the session — see 'detach'. The whole-line cases below
-- append a newline, which already builds a fresh array.
copy :: Editor -> (Editor, [Effect])
-- The PDF view has its own selection over the laid-out text (there is no
-- buffer to select in), and copying out of it is most of the reason it can
-- select at all. Detached like every other clipboard value: the slice would
-- otherwise pin the whole laid-out page it came from.
copy ed | Just pd <- edPdf ed =
  case Pdf.pdfSelection pd of
    Nothing -> (ed { edStatus = "Nothing selected \x2014 drag over the text to select it" }, [])
    Just _  ->
      let txt = detach (Pdf.pdfSelText pd)
      in (ed { edClipboard = txt, edStatus = "Copied" }, [EffCopy txt])
-- The formatted view has the same selection over the same kind of laid-out
-- text, and copying out of it is the same thing: what is on screen, detached,
-- since the slice would otherwise pin the whole laid-out document.
copy ed | Just rd <- edRtf ed =
  case Rtf.rtfSelection rd of
    Nothing -> (ed { edStatus = "Nothing selected \x2014 drag over the text to select it" }, [])
    Just _  ->
      let txt = detach (Rtf.rtfSelText rd)
      in (ed { edClipboard = txt, edStatus = "Copied" }, [EffCopy txt])
copy ed = case getSelection ed of
  Just (a, b) ->
    let txt = detach (textInRange a b (edBuffer ed))
    in (ed { edClipboard = txt, edStatus = "Copied" }, [EffCopy txt])
  Nothing ->
    let l   = posLine (edCursor ed)
        txt = getLine' l (edBuffer ed) <> "\n"
    in (ed { edClipboard = txt, edStatus = "Copied line" }, [EffCopy txt])

cut :: Editor -> (Editor, [Effect])
cut ed0
  | edReadOnly ed0 = (ed0 { edStatus = "File is read-only" }, [])
  | otherwise = case getSelection ed0 of
      Just (a, b) ->
        let txt = detach (textInRange a b (edBuffer ed0))
            ed1 = setDesired (afterEdit (removeSelection (beginEdit EKOther ed0)))
        in (ed1 { edClipboard = txt, edStatus = "Cut" }, [EffCopy txt])
      Nothing ->
        -- Cut the whole current line.
        let l   = posLine (edCursor ed0)
            txt = getLine' l (edBuffer ed0) <> "\n"
            ed1 = beginEdit EKOther ed0
            buf = edBuffer ed1
            ed2 = if lineCount buf == 1
                    then ed1 { edBuffer = emptyBuffer, edCursor = origin }
                    else let (b', c') = deleteRange (Pos l 0) (Pos (l + 1) 0) buf
                         in ed1 { edBuffer = b', edCursor = clampPos c' b' }
        in (setDesired (afterEdit ed2) { edClipboard = txt, edStatus = "Cut line" }, [EffCopy txt])

selectAll :: Editor -> Editor
selectAll ed | Just pd <- edPdf ed = ed { edPdf = Just (Pdf.pdfSelectAll pd) }
selectAll ed | Just rd <- edRtf ed = ed { edRtf = Just (Rtf.rtfSelectAll rd) }
selectAll ed =
  ensureVisible ed { edSelAnchor = Just origin
                   , edCursor = endPos (edBuffer ed)
                   , edLastEdit = EKNone }

------------------------------------------------------------------------------
-- Save-time fixups (trim trailing whitespace / ensure final newline)

-- | Apply the configured save-time cleanups to the active document, just
-- before its buffer is written: strip trailing whitespace (as an undoable
-- edit) and/or turn on the final newline. CSV tables and images are left
-- alone — whitespace can be data there.
applySaveFixups :: Editor -> Editor
applySaveFixups ed0 = ensureNl (trimStep ed0)
  where
    cfg = edConfig ed0
    plainDoc = isNothing (edCsv ed0) && not (bufferlessImage (edImage ed0))
    trimStep ed
      | cfgTrimTrailingWs cfg && plainDoc && not (edReadOnly ed) =
          case trimTrailingWs (edBuffer ed) of
            Nothing -> ed
            Just buf' ->
              let edU = beginEdit EKOther ed
              in setDesired (afterEdit edU
                   { edBuffer = buf'
                   , edCursor = clampPos (edCursor edU) buf'
                   , edSelAnchor = fmap (`clampPos` buf') (edSelAnchor edU) })
      | otherwise = ed
    ensureNl ed
      | cfgEnsureFinalNl cfg && plainDoc && not (edFinalNewline ed) =
          ed { edFinalNewline = True }
      | otherwise = ed

-- | The Save All variant: fix up the active document and every modified,
-- writable plain-text document in the zipper (those are the ones a Save All
-- writes), each with its own undo checkpoint.
applySaveFixupsAll :: Editor -> Editor
applySaveFixupsAll ed0 =
  let ed1 = applySaveFixups ed0
      cfg = edConfig ed0
      fixDoc d
        | not (docModified d) || isJust (docCsv d) || bufferlessImage (docImage d) || docReadOnly d = d
        | otherwise =
            let d1 = case trimTrailingWs (docBuffer d) of
                       Just b' | cfgTrimTrailingWs cfg ->
                         d { docBuffer = b'
                           , docCursor = clampPos (docCursor d) b'
                           , docSelAnchor = fmap (`clampPos` b') (docSelAnchor d)
                           , docUndo = pushHist maxUndo
                               (UndoState (docBuffer d) (docCursor d) (docSelAnchor d) False) (docUndo d)
                           , docRedo = Seq.empty, docLastEdit = EKNone }
                       _ -> d
            in if cfgEnsureFinalNl cfg && not (docFinalNewline d1)
                 then d1 { docFinalNewline = True }
                 else d1
  in ed1 { edBefore = map fixDoc (edBefore ed1), edAfter = map fixDoc (edAfter ed1) }

------------------------------------------------------------------------------
-- File properties (line ending / BOM) and the interactive status bar

eolName :: LineEnding -> String
eolName LF = "LF"; eolName CRLF = "CRLF"; eolName CR = "CR"

-- Recompute the modified flag after a metadata (EOL/BOM) change, respecting
-- whichever model is live (the CSV grid or the text buffer).
recomputeModified :: Editor -> Editor
recomputeModified ed = case edCsv ed of
  Just v  -> ed { edModified = Csv.isModified v || metaModified ed }
  Nothing -> ed { edModified = metaModified ed || bufModified ed (edBuffer ed) }

-- | Switch the line ending the file will be saved with (LF ⇄ CRLF; legacy CR
-- files convert to LF). Applies on the next save.
cycleLineEnding :: Editor -> Editor
cycleLineEnding ed
  | isJust (edImage ed) = ed { edStatus = "Not available in image view" }
  | edReadOnly ed       = ed { edStatus = "File is read-only" }
  | otherwise =
      let new = case edLineEnding ed of LF -> CRLF; _ -> LF
          ed1 = recomputeModified ed { edLineEnding = new }
      in ed1 { edStatus = T.pack ("Line endings: " ++ eolName new ++ " (written on save)") }

-- | Toggle the UTF-8 byte-order mark the file will be saved with.
toggleBom :: Editor -> Editor
toggleBom ed
  | isJust (edImage ed) = ed { edStatus = "Not available in image view" }
  | edReadOnly ed       = ed { edStatus = "File is read-only" }
  | otherwise =
      let new = case edEncoding ed of Utf8 -> Utf8Bom; Utf8Bom -> Utf8
          ed1 = recomputeModified ed { edEncoding = new }
      in ed1 { edStatus = if new == Utf8Bom then "UTF-8 BOM will be written on save"
                                            else "UTF-8 BOM will be removed on save" }

-- | View ▸ Theme confirmed a pick: switch the colour palette for this
-- session (the config file's @theme =@ key sets the startup default;
-- choosing @auto@ returns to following the terminal's background).
applyTheme :: ThemeName -> Editor -> Editor
applyTheme new ed =
  syncTermTheme ed { edConfig = (edConfig ed) { cfgTheme = new }
                   , edStatus = T.pack $ case new of
                       ThemeAuto -> "Theme: auto (following the terminal's background)"
                       _ -> "Theme: " ++ themeLabel new
                            ++ " (set theme = " ++ themeLabel new ++ " in the config to keep it)" }

-- | The theme's config-file word, doubling as its UI label (menu, settings) —
-- keeping them one string means "set theme = <label>" advice always parses.
themeLabel :: ThemeName -> String
themeLabel ThemeDark = "dark-terminal"; themeLabel ThemeLight = "light-terminal"
themeLabel ThemeAuto = "auto"; themeLabel ThemeCherryBlossom = "cherry-blossom"
themeLabel ThemeFlashbang = "flashbang"; themeLabel ThemeMidnight = "midnight"
themeLabel ThemeGraphite = "graphite"

------------------------------------------------------------------------------
-- The Settings dialog (File ▸ Settings…)

-- | The Settings dialog's rows in display/focus order: section header, label,
-- values, how to read the current value's index out of a 'Config', and the
-- one-line hint shown while the row is focused. This list is the single
-- source of truth for what row k means — the hub's @applySettingRow@
-- interprets the same indices, and a Spec test keeps the two in step.
settingsSpec :: [(Maybe Text, Text, [Text], Config -> Int, Text)]
settingsSpec =
  [ ( Just "Editing", "Tab width", map (T.pack . show) [1 .. 16 :: Int]
    , \c -> cfgTabWidth c - 1
    , "Columns per tab stop (1-16)." )
  , ( Nothing, "Indent with", ["tabs", "spaces"]
    , boolIx cfgTabsToSpaces
    , "What pressing Tab inserts." )
  , ( Nothing, "Auto-indent", offOn
    , boolIx cfgAutoIndent
    , "New lines copy the previous line's indentation." )
  , ( Just "Display", "Theme", map (T.pack . themeLabel) themeChoices
    , themeIndex . cfgTheme
    , "'auto' follows the terminal's light or dark background." )
  , ( Nothing, "Word wrap", offOn
    , boolIx cfgWordWrap
    , "Wrap long lines instead of scrolling sideways (Alt+Z)." )
  , ( Nothing, "Line numbers", offOn
    , boolIx cfgLineNumbers
    , "Show the line-number gutter (Alt+L)." )
  , ( Nothing, "Whitespace markers", offOn
    , boolIx cfgShowWhitespace
    , "Make spaces and tabs visible (Alt+W)." )
  , ( Nothing, "Vertical scroll bar", offOn
    , boolIx cfgScrollBarV
    , "Show the scroll bar along the right edge." )
  , ( Nothing, "Horizontal scroll bar", offOn
    , boolIx cfgScrollBarH
    , "Bottom bar; drags by character, even in table view." )
  , ( Just "Files", "Trim trailing whitespace", offOn
    , boolIx cfgTrimTrailingWs
    , "Strip line-end whitespace when saving (an undoable edit)." )
  , ( Nothing, "Final newline", offOn
    , boolIx cfgEnsureFinalNl
    , "Make sure saved files end with a newline." )
  , ( Nothing, "Freeze CSV header", offOn
    , boolIx cfgFreezeHeader
    , "Keep a table's first row pinned while scrolling." )
  , ( Nothing, "Crash-recovery journal", offOn
    , boolIx cfgJournal
    , "Cache buffer contents under ~/.cache/cmedit for crash recovery and session snapshots; off when editing secrets." )
  , ( Nothing, "Restore session on start", offOn
    , boolIx cfgRestoreSession
    , "Reopen this directory's session (files and folder) when started with no arguments." )
  , ( Nothing, "Open SVG files as", ["source", "picture"]
    , boolIx cfgSvgPicture
    , "The picture they draw, or their markup (Alt+T switches either way)." )
  , ( Nothing, "Open PDF files as", ["auto", "pages", "reflow"]
    , \c -> case cfgPdfView c of PageViewAuto -> 0; PageViewPage -> 1; PageViewReflow -> 2
    , "Pages as pictures, or reflowed text; auto shows pages when the terminal draws pixels." )
  , ( Nothing, "Page view layout", ["fit page", "fit width"]
    , \c -> case cfgPdfFit c of PageFitPage -> 0; PageFitWidth -> 1
    , "One page in the window, or a continuous column of pages as wide as the window (W switches)." )
  , ( Nothing, "Dragging over a page", ["zooms", "selects text"]
    , \c -> case cfgPdfDrag c of PageDragZoom -> 0; PageDragSelect -> 1
    , "Zoom into the box, or select the text inside it for Ctrl+C (S switches)." )
  , ( Nothing, "Open DOCX files as", ["auto", "pages", "reflow"]
    , \c -> case cfgDocxView c of PageViewAuto -> 0; PageViewPage -> 1; PageViewReflow -> 2
    , "Laid-out pages, or reflowed text; auto shows pages when the terminal draws pixels." )
  , ( Nothing, "Reload files changed on disk", offOn
    , boolIx cfgAutoReload
    , "Reload an open file with no unsaved edits when it changes on disk; Ctrl+Z undoes the reload." )
  , ( Nothing, "Folder view", offOn
    , boolIx cfgFolderView
    , "Opening a folder also shows it as icons and thumbnails (terminals that draw pixels)." )
  , ( Nothing, "Folder view font", ["terminal", "CMeDit Fine"]
    , boolIx cfgFolderFont
    , "File names in the editor's own reading face, drawn as pixels, or in the terminal's font." )
  , ( Nothing, "Folder view follows terminal", offOn
    , boolIx cfgFolderFollowTerm
    , "A cd in the terminal panel's shell takes the folder view in front there too." )
  , ( Nothing, "Folder view git status", offOn
    , boolIx cfgFolderGit
    , "Badge tiles in a git work tree: modified, staged, untracked, conflicted; ignored ones dimmed." )
  , ( Nothing, "Folder view layout", ["grid", "details"]
    , \c -> case cfgFolderLayout c of FolderGrid -> 0; FolderDetails -> 1
    , "Icons and thumbnails, or a list with sizes and dates (Ctrl+1 / Ctrl+2 switch a view)." )
  , ( Nothing, "Folder view sort", ["name", "date modified", "size", "type"]
    , \c -> fromEnum (cfgFolderSort c)
    , "The order a new folder view lists entries in (Alt+S changes a view's)." )
  , ( Nothing, "Folder view sort descending", offOn
    , boolIx cfgFolderSortDesc
    , "Z to A, newest or largest first." )
  , ( Nothing, "Folder view folders first", offOn
    , boolIx cfgFolderDirsFirst
    , "List folders before files in either direction." )
  -- Linting rows (row 'nEditingSettings' onward). The master switch first, then
  -- one row per 'linters' entry in table order. Per-linter hints and the
  -- availability notes are filled in by 'mkSettings' from 'edLintAvail'.
  , ( Just "Linting", "Linting", offOn
    , boolIx cfgLint
    , "Run external linters on the active file." )
  ] ++
  [ ( Nothing, T.pack (linName l), offOn
    , \c -> if lintOnOf c (linId l) then 1 else 0
    , "" )
  | l <- linters ] ++
  -- The terminal panel's rows (row 'termSettingsBase' onward). A value set
  -- by hand in the config file shows as "custom" (or the nearest choice),
  -- and the hub leaves it alone until another value is picked.
  [ ( Just "Terminal", "Shell", ["$SHELL", "bash", "zsh", "fish", "sh", "custom"]
    , \c -> maybe (length termShellChoices) id (lookup (cfgTermShell c) (zip termShellChoices [0 ..]))
    , "The program the terminal panel runs; a path set in the config file shows as custom." )
  , ( Nothing, "Panel height", ["20%", "25%", "30%", "40%", "50%"]
    , \c -> nearestIx id termHeightChoices (cfgTermHeight c)
    , "The panel's share of the rows until its top edge is dragged." )
  , ( Nothing, "Scrollback lines", map (T.pack . show) termScrollbackChoices
    , \c -> nearestIx fromIntegral termScrollbackChoices (cfgTermScrollback c)
    , "Lines each new terminal keeps above its screen." )
  , ( Nothing, "Shell integration", offOn
    , boolIx cfgTermIntegration
    , "Load cmedit's integration into bash, zsh and fish (command blocks, the working directory)." )
  , ( Nothing, "Terminal key", ["Ctrl+`", "Alt+`", "Ctrl+\\", "custom"]
    , \c -> maybe (length termKeyChoices) id (lookup (cfgTermKey c) (zip termKeyChoices [0 ..]))
    , "Shows the panel and moves between it and the document; never sent to the shell." )
  , ( Nothing, "Notify after", ["off", "5 s", "10 s", "30 s", "1 min", "5 min"]
    , \c -> nearestIx fromIntegral termNotifyChoices (cfgTermNotifyAfter c)
    , "Announce a command that ran at least this long when it ends out of sight." )
  ]
  where
    offOn = ["off", "on"]
    boolIx f c = if f c then 1 else 0

-- | Build the Settings dialog from the session-effective config (the hub
-- reconciles the session toggles into the config before calling this, so the
-- rows always show what the editor is actually doing). Focus starts on the
-- first row; changes apply live and Save/Cancel commit or revert them.
mkSettings :: LintAvail -> Config -> Dialog
mkSettings avail cfg = Dialog DKSettings "Settings" [] []
  [ let (hint', note') = case linterForSettingsRow i of
                           Just l  -> lintRowHintNote avail l   -- per-linter row: availability-derived
                           Nothing -> (hint, Nothing)
    in Choice lbl vals (ixOf cfg) hdr hint' note'
  | (i, (hdr, lbl, vals, ixOf, hint)) <- zip [0 ..] settingsSpec ]
  ["Save", "Cancel"] 0 "" False

-- | The page view's status text: "Page 3/12 · 100%", what is still on its
-- way, and that a cell picture is a thumbnail.
pageStatus :: PageView -> String
pageStatus pv =
  let pic = pvPic pv
      vd = idVec pic
      (vw, vh) = imageDims pic
      zoom = case idCrop pic of
        Nothing -> 100
        Just (_, _, w, h) -> round (100 * max (fromIntegral vw / fromIntegral (max 1 w))
                                             (fromIntegral vh / fromIntegral (max 1 h)) :: Double) :: Int
      pending = case vd of
        Just v | vdSeq v /= pvPage pv -> "  rendering\x2026"
               | vdExhausted v || vdCellsPartial v -> "  (truncated)"
               | (n : _) <- vdRasterNotes v -> "  (" ++ n ++ ")"
        _ -> ""
  in "Page " ++ show (pvPage pv) ++ "/" ++ pageCount pv ++ " \xb7 " ++ show zoom ++ "%" ++ pending ++ "   PDF "

-- | The page count as the status line shows it: @37…@ while a DOCX is still
-- being paginated (the count is the pages laid out so far).
pageCount :: PageView -> String
pageCount pv = show (pvPages pv) ++ (if pvPagesKnown pv then "" else "\x2026")

-- | The page view's status in either layout, with the drag tool when it
-- selects: "Page 3/12 · Width 100% · Select".
pageStatusFor :: Editor -> PageView -> String
pageStatusFor ed pv = case stripState ed of
  Just _ ->
    let pending = if stripScreenReady ed then "" else "  rendering\x2026"
    in label ("Page " ++ show (pvPage pv) ++ "/" ++ pageCount pv ++ " \xb7 Width "
         ++ show (round (100 * pvZoom pv) :: Int) ++ "%" ++ tool ++ pending ++ "   PDF ")
  Nothing -> let s = pageStatus pv
                 (a, b) = T.breakOn "   PDF " (T.pack s)
             in label (if null tool then s else T.unpack a ++ tool ++ T.unpack b)
  where tool = if pvDrag pv == PageDragSelect then " \xb7 Select" else ""
        -- the format's name ends the zone ("PDF " for a PDF, "DOCX " for a DOCX)
        label str = case pageSrcLabel ed of
          "PDF" -> str
          other -> let (a, _) = T.breakOn "   PDF " (T.pack str) in T.unpack a ++ "   " ++ other ++ " "

-- | The folder view's status: what is selected and where, then FOLDER or
-- SEARCH. One file: "Image · 2.4 MB · 2025-03-14 09:12   5/47   FOLDER ";
-- several marked: their totals ('dirTotalsStatus'); the parent tile or
-- nothing selected: the folder's counts ("3 folders, 12 files · 48.2 MB").
dirViewStatus :: DirView -> String
dirViewStatus = dirViewStatusWith True

-- | 'dirViewStatus' as the status bar shows it: without the selected
-- entry's date when the message on the left (a copy's progress and "Esc
-- to cancel", a finished download's new name, an error) would otherwise
-- be cut, because that message is the news. The one exception is the
-- view's own "Folder <path>" note, which only repeats the breadcrumbs: it
-- is cut as usual and the date stays. The left part is measured as
-- 'Render.drawStatus' lays it out (marker, file position, name, @[RO]@).
dirViewStatusFor :: Editor -> DirView -> String
dirViewStatusFor ed dv
  | T.null msg || pathNote || fits full = full
  | otherwise = dirViewStatusWith False dv
  where
    msg = edStatus ed
    pathNote = case T.stripPrefix "Folder " msg of
      Just p -> trimSep (T.unpack p) == trimSep (dvPath dv)
      Nothing -> False
    trimSep q = let r = reverse (dropWhile (`elem` ("/\\" :: String)) (reverse q)) in if null r then q else r
    full = dirViewStatusWith True dv
    cols = snd (edSize ed)
    nDocs = length (edBefore ed) + 1 + length (edAfter ed)
    tabs = if nDocs > 1 then 4 + 2 * length (show nDocs) else 0
    left = 3 + tabs + strCells (activeDocName ed) + 5
    fits r = textCells msg <= cols - strCells r - 2 - (left + 2)

dirViewStatusWith :: Bool -> DirView -> String
dirViewStatusWith withDate dv =
  let -- (a placeholder for a new item is not counted: it is not there yet)
      ph = case dvPhantom dv of
        Just p | not (DV.dvSearching dv) -> DV.indexOfPath (dePath p) dv
        _ -> Nothing
      n = DV.dvShownCount dv - maybe 0 (const 1) ph
      m = DV.dvMarkCount dv
      what
        | m > 1 = dirTotalsStatus dv
        | otherwise = case DV.dvSelected dv of
            Just e | DV.deParent e -> dirCountsStatus dv
                   | otherwise -> intercalate " \xb7 " $
                       [ iconLabel (DV.deKind e) ]
                       ++ [ humanSize s | not (DV.deIsDir e), Just s <- [DV.deSize e] ]
                       ++ [ DV.fmtModifiedFull (DV.deTzMin e) t | withDate, Just t <- [DV.deMtime e] ]
            Nothing -> dirCountsStatus dv
      pos = case ph of
        _ | n == 0 -> ""
        Just i | i == dvSel dv -> ""
               | i < dvSel dv -> show (dvSel dv) ++ "/" ++ show n
        _ -> show (DV.dvSel dv + 1) ++ "/" ++ show n
      sep a b = if null a || null b then a ++ b else a ++ "   " ++ b
  in sep (sep what pos) (if DV.dvSearching dv then "SEARCH " else "FOLDER ")

-- | The marked entries' totals (plan 0050, section 4b): "3 selected ·
-- 48.2 MB" (the files' sizes), "5 selected · 48.2 MB + 2 folders" (folders
-- are counted, not walked), "2 folders selected". Search hits carry no
-- sizes, so theirs is the count alone.
dirTotalsStatus :: DirView -> String
dirTotalsStatus dv0 =
  let -- maintained with the marks ('DV.withTotals'); a view whose marks
      -- were set some other way (a test) is counted here instead
      dv = if DV.mtCount (dvMarkTotals dv0) == DV.dvMarkCount dv0 then dv0 else DV.withTotals dv0
      DV.MarkTotals n nd bytes sized = dvMarkTotals dv
      nf = n - nd
      bytesS = if sized == 0 then "" else " \xb7 " ++ humanSize bytes
      folders = if nd == 0 then "" else (if null bytesS then " \xb7 " else " + ") ++ plural nd "folder"
  in if nf == 0 && nd > 0 then plural nd "folder" ++ " selected"
     else show n ++ " selected" ++ bytesS ++ folders
  where plural k w = show k ++ " " ++ w ++ (if k == 1 then "" else "s")

-- | The folder's counts with nothing (or the parent tile) selected: "3
-- folders, 12 files · 48.2 MB" (what shows: hidden files only when they
-- do); a search's hits are counted as matches.
dirCountsStatus :: DirView -> String
dirCountsStatus dv
  | not (dvLoaded dv) = ""
  | DV.dvSearching dv = let k = DV.dvShownCount dv in show k ++ (if k == 1 then " match" else " matches")
  | otherwise =
      let es = [ e | e <- toList (DV.dvShown dv), not (DV.deParent e), not (DV.dvIsPhantom e dv) ]
          nd = length (filter DV.deIsDir es)
          nf = length es - nd
          bytes = sum [ s | e <- es, not (DV.deIsDir e), Just s <- [DV.deSize e] ]
          plural k w = show k ++ " " ++ w ++ (if k == 1 then "" else "s")
      in plural nd "folder" ++ ", " ++ plural nf "file" ++ (if nf > 0 then " \xb7 " ++ humanSize bytes else "")

-- | The clickable regions of the status bar's right side.
data StatusZone = SZGoTo | SZOverwrite | SZEncoding | SZLineEnding | SZDiagnostics
  deriving (Eq, Show)

-- | The status bar's right-hand text and its clickable zones as
-- @(startCol, length, zone)@ offsets *within that text* (it is drawn
-- right-aligned). One builder shared by the renderer and mouse hit-testing so
-- they can never disagree.
statusRightInfo :: Editor -> (String, [(Int, Int, StatusZone)])
statusRightInfo ed = flatten segs
  where
    Pos l c = edCursor ed
    selInfo = case getSelection ed of
      Just (a, b) -> "  Sel " ++ show (T.length (textInRange a b (edBuffer ed)))
      Nothing -> ""
    enc = case edEncoding ed of Utf8 -> "UTF-8"; Utf8Bom -> "UTF-8-BOM"
    eol = eolName (edLineEnding ed)
    ovr = if edOverwrite ed then "OVR" else "INS"
    plain s = (s, Nothing)
    zone z s = (s, Just z)
    -- The paged view has no cursor column, no selection and no encoding to
    -- toggle; what matters is where you are in a very large file. Clicking it
    -- opens Go To Line, which is the one in-file jump the view supports.
    segs = case edPager ed of
      Just pg -> [ zone SZGoTo (Pg.pagerStatus pg) ]
      -- The folder view has no cursor, encoding or line ending: what the
      -- selected tile is, and where it is among the tiles.
      Nothing | Just dv <- edDirView ed -> [ plain (dirViewStatusFor ed dv) ]
      -- The PDF view has no cursor, no selection and nothing writable; what
      -- matters is which page you are on, and clicking it opens Go To Page.
      Nothing | pageViewOn ed, Just pv <- edPageView ed -> [ zone SZGoTo (pageStatusFor ed pv) ]
      Nothing | Just pd <- edPdf ed -> [ zone SZGoTo (Pdf.pdfStatus pd) ]
      -- The formatted view has no cursor and no selection, and its line
      -- numbers are laid-out rows rather than file lines, so Go To Line does
      -- not apply. The line ending still does: the buffer underneath is a
      -- real text file that Save writes.
      Nothing -> case edRtf ed of
        -- A container-derived formatted view (DOCX, EPUB) has no buffer, so
        -- there is no line ending to show or click either.
        Just rd | Rtf.rtfDerived rd -> [ zone SZGoTo (Rtf.rtfStatus rd) ]
                | otherwise -> [ plain (Rtf.rtfStatus rd), zone SZLineEnding eol, plain " " ]
        Nothing -> segsDoc
    segsDoc = case edImage ed of
      Just idoc | Just vd <- idVec idoc ->
        let m = picViewWord (picView ed idoc)
            what = case (vdScene vd, vdError vd) of
              (Just _, _) -> "SVG  " ++ svgSizeLabel vd
              (Nothing, Just _) -> "SVG (not shown)"
              _ -> "SVG  rendering\x2026"
            extra | vdExhausted vd = "  (truncated)"
                  | (n : _) <- vdRasterNotes vd = "  (" ++ n ++ ")"
                  | otherwise = ""
        in [ plain (what ++ extra ++ "   PICTURE/" ++ m ++ " ") ]
      Just idoc ->
        let img = idImage idoc
            m   = picViewWord (picView ed idoc)
            nf  = length (idFrames idoc)
            anim = if nf > 1
                     then "frame " ++ show (idFrame idoc + 1) ++ "/" ++ show nf ++ "  "
                     else ""
            (fw, fh) = idFull idoc
            ad = idAnno idoc
            toolNote
              | not (adOn ad) || isJust (adCrop ad) = ""
              | adPickSrc ad = "Pick source\x2026  "
              | apTool (edAnnoPrefs ed) == THeal =
                  if isJust (adSrc ad) then "Heal: from source  " else "Heal: auto  "
              | apTool (edAnnoPrefs ed) == TClone =
                  if isJust (adSrc ad) then "Clone: source set  " else "Clone: no source  "
              | otherwise = ""
        in [ plain (toolNote ++ anim ++ imgFmt img ++ "  " ++ show fw ++ "\xd7" ++ show fh
                    ++ imageScaleNote ed idoc ++ "   IMAGE/" ++ m ++ " ") ]
      Nothing -> case edCsv ed of
        Just v ->
          let (r0, c0, r1, c1) = Csv.selRect v
              cellRef = "Cell " ++ Csv.colLabel (csvCurCol v) ++ show (csvCurRow v + 1)
              selRef  = if Csv.hasSelection v
                          then cellRef ++ "  " ++ show (r1 - r0 + 1)
                                 ++ "\xd7" ++ show (c1 - c0 + 1) ++ " sel"
                          else cellRef
              dims = show (Csv.nRows v) ++ " rows x " ++ show (Csv.nCols v) ++ " cols"
          -- A workbook says which sheet instead of which line ending: there
          -- is no text file underneath one, and the sheet is what moves.
          in case edSheets ed of
               Just wb -> [ plain (selRef ++ "   " ++ dims ++ "   ")
                          , zone SZGoTo (Xlsx.wbStatus wb) ]
               Nothing -> [ plain (selRef ++ "   " ++ dims ++ "   TABLE  ")
                          , zone SZLineEnding eol, plain " " ]
        Nothing ->
          -- A diagnostics count zone (errors/warnings), shown only when the
          -- active document has any, prefixed with the tool(s) that produced
          -- them ("ruff: 2E 1W"); clicking it jumps to the next problem.
          -- ASCII only — the zone offsets assume 1 char = 1 cell.
          let (nE, nW) = diagCounts ed
              tools = intercalate "+" (diagToolNames ed)
              diagSeg = if null (edDiags ed) then []
                        else [ zone SZDiagnostics (tools ++ ": " ++ show nE ++ "E " ++ show nW ++ "W"), plain "  " ]
              -- Live counters first, so they never displace the zones whose
              -- click offsets matter (they are plain text, no zone of their own).
              statsSeg = case edStats ed of
                Nothing -> []
                Just t  -> [ plain (T.unpack t ++ "  ") ]
              proseSeg = if proseModeActive ed then [ plain "Prose  " ] else []
              zoomSeg = if textOverlayActive ed && edTextZoom ed /= 0
                          then [ plain (show (textZoomPercent (edTextZoom ed)) ++ "%  ") ]
                          else []
          in statsSeg ++ proseSeg ++ zoomSeg ++ diagSeg ++
          [ zone SZGoTo ("Ln " ++ show (l + 1) ++ ", Col " ++ show (c + 1))
          , plain selInfo, plain "   "
          , zone SZOverwrite ovr, plain "  "
          , zone SZEncoding enc, plain "  "
          , zone SZLineEnding eol, plain " " ]
    flatten = go 0 [] []
      where
        go _ accS accZ [] = (concat (reverse accS), reverse accZ)
        go col accS accZ ((s, mz) : rest) =
          let len = strCells s   -- cells, not characters: a sheet name may be wide
              accZ' = case mz of Just z -> (col, len, z) : accZ; Nothing -> accZ
          in go (col + len) (s : accS) accZ' rest

-- A left press on the status bar row (mirrors 'menuBarPress').
statusBarPress :: Editor -> MouseEvent -> Bool
statusBarPress ed me =
  edShowStatus ed && mePressed me && not (meDrag me) && meButton me == MBLeft
    && meRow me == loStatusRow (computeLayout ed)

-- Dispatch a click on one of the status bar's zones.
statusClick :: Int -> Editor -> (Editor, [Effect])
statusClick col ed =
  let lo = computeLayout ed
      (txt, zones) = statusRightInfo ed
      rel = col - max 0 (loCols lo - strCells txt)
  in case [ z | (s, len, z) <- zones, rel >= s, rel < s + len ] of
       (SZGoTo : _)       -> noEff (openGoTo ed)
       (SZOverwrite : _)  -> noEff ed { edOverwrite = not (edOverwrite ed)
                                      , edStatus = if edOverwrite ed then "Insert mode" else "Overwrite mode" }
       (SZEncoding : _)   -> noEff (toggleBom ed)
       (SZLineEnding : _) -> noEff (cycleLineEnding ed)
       (SZDiagnostics : _) -> noEff (jumpNextDiag ed)
       _                  -> noEff ed

openGoTo :: Editor -> Editor
openGoTo ed = openDialog dlg ed
  where
    -- Whatever unit the active view is actually divided into. A laid-out row
    -- number would mean nothing in any of these, which is the point of asking
    -- for something else instead ('Cmedit.EditorDoc.gotoLine' reads it).
    dlg | isJust (edPdf ed) || docxPageOn ed = mkGoToPage
        | isJust (edSheets ed)             = mkGoToUnit "Sheet"
        | Just rd <- edRtf ed
        , Rtf.rtfSectionCount rd > 0       = mkGoToUnit "Chapter"
        | otherwise                        = mkGoToLine

-- | Jump to the next diagnostic after the cursor in (line, col) order, wrapping
-- to the first; a no-op with a "No problems" note when there are none. The
-- target column is clamped to the (possibly stale) line, the view is scrolled
-- to show it, and the move is recorded in the navigation history like other
-- user-initiated jumps.
jumpNextDiag :: Editor -> Editor
jumpNextDiag ed = case edDiags ed of
  [] -> ed { edStatus = "No problems" }
  ds ->
    let Pos cl cc = edCursor ed
        after  = [ d | d <- ds, (dgLine d, dgCol d) > (cl, cc) ]
        target = case after of (d : _) -> d; [] -> head ds
        k      = length (takeWhile (/= target) ds) + 1
        n      = length ds
        tl     = min (max 0 (dgLine target)) (max 0 (lineCount (edBuffer ed) - 1))
        line   = getLine' tl (edBuffer ed)
        tc     = min (max 0 (dgCol target)) (T.length line)
        pos    = Pos tl tc
        ed1    = pushNavIfFar (edPath ed) pos ed
        codeS  = if T.null (dgCode target) then "" else T.unpack (dgCode target) ++ " "
        msg    = "Problem " ++ show k ++ " of " ++ show n ++ ": "
                   ++ codeS ++ T.unpack (dgMsg target)
    in ensureVisible ed1
         { edCursor = pos, edSelAnchor = Nothing
         , edDesiredCol = colToDisplay (tabWidthOf ed) tc line
         , edStatus = T.pack msg }

-- | The bracket pair to highlight this frame: the bracket at/before the cursor
-- and its partner. Empty outside plain-text view or when nothing matches.
bracketPair :: Editor -> [Pos]
bracketPair ed
  | isJust (edCsv ed) || isJust (edImage ed) = []
  | otherwise = case matchBracket (edCursor ed) (edBuffer ed) of
      Just (a, b) -> [a, b]
      Nothing     -> []

-- | Ctrl+] / Find ▸ Go to Bracket: jump to the matching bracket.
gotoBracket :: Editor -> Editor
gotoBracket ed
  | isJust (edImage ed) = ed { edStatus = "Not available in image view" }
  | isJust (edCsv ed)   = ed { edStatus = "Bracket jump works in text view (Alt+T to switch)" }
  | otherwise = case matchBracket (edCursor ed) (edBuffer ed) of
      Just (_, p) -> moveHoriz False (const p) (pushNavIfFar (edPath ed) p ed)
      Nothing     -> ed { edStatus = "No matching bracket here" }

-- Home toggles between first non-blank and column 0 (a common nicety).
smartHome :: Editor -> Pos
smartHome ed =
  let Pos l c = edCursor ed
      line = getLine' l (edBuffer ed)
      firstNonBlank = T.length (T.takeWhile isSpace line)
  in if c == firstNonBlank then Pos l 0 else Pos l firstNonBlank

scrollLine :: Int -> Editor -> Editor
scrollLine delta ed =
  let nLines = lineCount (edBuffer ed)
      top' = max 0 (min (nLines - 1) (edTop ed + delta))
      th = textVisHeight ed
      Pos l c = edCursor ed
      l' | l < top'           = top'
         | l >= top' + th     = top' + th - 1
         | otherwise          = l
  in ed { edTop = top', edScrollPx = 0, edCursor = clampPos (Pos l' c) (edBuffer ed) }

-- | Smooth sub-cell vertical scrolling in Kitty graphical text mode (plan 0049
-- Phase 2). Advances @(edTop, edScrollPx)@ by @deltaPx@ pixels and keeps the
-- cursor inside the visible range. Falls back to 'scrollLine' when inactive.
scrollTextPx :: Int -> Editor -> Editor
scrollTextPx deltaPx ed = case (proseMetricsFor ed, textGfxGeom ed) of
  (Just pm, Just _) ->
    let buf    = edBuffer ed
        nLines = lineCount buf
        isMd   = isMarkdownPath (edPath ed)
        lineH li = max 1 (proseLineTotalHeight ed pm isMd li (isMd && inFenceAt buf li))
        stepDown top spx rem
          | rem <= 0 = (top, spx)
          | otherwise =
              let h = lineH top
              in if top >= nLines - 1
                   then (top, min (max 0 (h - pmBaseH pm)) (spx + rem))
                   else if spx + rem < h
                     then (top, spx + rem)
                     else stepDown (top + 1) 0 (spx + rem - h)
        stepUp top spx rem
          | rem <= 0   = (top, spx)
          | rem <= spx = (top, spx - rem)
          | top <= 0   = (0, 0)
          | otherwise  =
              let hPrev = lineH (top - 1)
              in stepUp (top - 1) hPrev (rem - spx)
        top0 = max 0 (min (nLines - 1) (edTop ed))
        spx0 = max 0 (edScrollPx ed)
        (top', spx')
          | deltaPx >= 0 = stepDown top0 spx0 deltaPx
          | otherwise    = stepUp top0 spx0 (-deltaPx)
        edScrolled = ed { edTop = top', edScrollPx = spx' }
        visItems = proseViewportItems edScrolled pm
        lastVis  = case reverse visItems of
          (it : _) -> pviLine it
          []       -> top'
        Pos l c = edCursor ed
        l' | l < top'    = top'
           | l > lastVis = lastVis
           | otherwise   = l
    in edScrolled { edCursor = clampPos (Pos l' c) buf }
  (Nothing, Just g) ->
    let lineH  = max 1 (tggCh g)
        nLines = lineCount (edBuffer ed)
        maxPx  = max 0 ((nLines - 1) * lineH)
        curPx  = edTop ed * lineH + max 0 (min (lineH - 1) (edScrollPx ed))
        newPx  = max 0 (min maxPx (curPx + deltaPx))
        (top', spx0) = newPx `divMod` lineH
        spx'   = if top' >= nLines - 1 then 0 else spx0
        th     = max 1 (tggFullRows g)
        Pos l c = edCursor ed
        l' | l < top'       = top'
           | l >= top' + th = top' + th - 1
           | otherwise      = l
    in ed { edTop = top', edScrollPx = spx', edCursor = clampPos (Pos l' c) (edBuffer ed) }
  _ -> scrollLine (if deltaPx >= 0 then 3 else -3) ed

-- | Step graphical text zoom by @delta@ (clamped to 'textZoomMin'..'textZoomMax').
textZoomBy :: Int -> Editor -> Editor
textZoomBy delta ed =
  let z' = max textZoomMin (min textZoomMax (edTextZoom ed + delta))
      ed1 = ed { edTextZoom = z', edScrollPx = 0
               , edStatus = T.pack ("Text zoom: " ++ show (textZoomPercent z') ++ "%") }
  in ensureVisible ed1

-- | Reset graphical text zoom back to 100% (1:1 terminal cell size).
textZoomReset :: Editor -> Editor
textZoomReset ed =
  let ed1 = ed { edTextZoom = 0, edScrollPx = 0
               , edStatus = "Text zoom: 100%" }
  in ensureVisible ed1

-- | Pan the view horizontally (Shift+wheel / a horizontal wheel), pulling the
-- cursor along so it stays on screen — the horizontal twin of 'scrollLine'.
-- A no-op under word wrap, where there is no horizontal scroll.
scrollCol :: Int -> Editor -> Editor
scrollCol delta ed
  | edWordWrap ed = ed
  | otherwise =
      let left' = max 0 (edLeft ed + delta)
          tw = textVisWidth ed
          tabw = tabWidthOf ed
          Pos l c = edCursor ed
          line = getLine' l (edBuffer ed)
          dcol = colToDisplay tabw c line
          dcol' | dcol < left'           = left'
                | dcol >= left' + tw     = left' + tw - 1
                | otherwise              = dcol
          c' = displayToCol tabw dcol' line
          ed1 = ed { edLeft = left', edCursor = clampPos (Pos l c') (edBuffer ed) }
      in ed1 { edDesiredCol = curDisplayCol ed1 }

outdentSelection :: Editor -> Editor
outdentSelection ed0 =
  let tw = tabWidthOf ed0
      (a, b) = fromMaybe (edCursor ed0, edCursor ed0) (getSelection ed0)
      ls = [posLine a .. posLine b]
      ed1 = beginEdit EKOther ed0
      stripOne li bf =
        let line = getLine' li bf
            ws   = T.length (T.takeWhile (== ' ') (T.take tw line))
            n    = if not (T.null line) && T.head line == '\t' then 1 else ws
        in fst (deleteRange (Pos li 0) (Pos li n) bf)
      buf' = foldl (flip stripOne) (edBuffer ed1) ls
  in afterEdit ed1 { edBuffer = buf'
                   , edCursor = clampPos (edCursor ed1) buf'
                   , edSelAnchor = fmap (`clampPos` buf') (edSelAnchor ed1) }

------------------------------------------------------------------------------
-- Line operations (duplicate / move / delete / join)

-- Why these are refused outside the plain-text view (the table's grid — not
-- 'edBuffer' — is the live model there; images are read-only).
lineOpBlocked :: Editor -> Maybe Text
lineOpBlocked ed
  | isJust (edImage ed) = Just "Not available in image view"
  | isJust (edCsv ed)   = Just "Line operations work in text view (Alt+T to switch)"
  | edReadOnly ed       = Just "File is read-only"
  | otherwise           = Nothing

-- The inclusive range of buffer lines the selection touches (or the cursor's
-- line). A selection ending at column 0 does not include that final line, so
-- selecting two whole lines (Shift+Down twice, or triple-click) operates on
-- exactly those two.
selLineSpan :: Editor -> (Int, Int)
selLineSpan ed = case getSelection ed of
  Just (a, b) | posLine b > posLine a && posCol b == 0 -> (posLine a, posLine b - 1)
              | otherwise                              -> (posLine a, posLine b)
  Nothing -> let l = posLine (edCursor ed) in (l, l)

-- | Duplicate the selected lines (or the cursor line) below themselves. With
-- @down@ the cursor (and selection) move onto the new lower copy; without, they
-- stay on the upper one — matching Copy Line Down / Up.
duplicateLinesDir :: Bool -> Editor -> Editor
duplicateLinesDir down ed0 = case lineOpBlocked ed0 of
  Just msg -> ed0 { edStatus = msg }
  Nothing ->
    let ed1 = beginEdit EKOther ed0
        (a, b) = selLineSpan ed1
        buf = edBuffer ed1
        block = T.intercalate "\n" [ getLine' i buf | i <- [a .. b] ]
        buf' = fst (insertText (Pos b (lineLen b buf)) (T.cons '\n' block) buf)
        n = b - a + 1
        shift (Pos l c) = if down then Pos (l + n) c else Pos l c
    in setDesired (afterEdit ed1 { edBuffer = buf'
                                 , edCursor = shift (edCursor ed1)
                                 , edSelAnchor = fmap shift (edSelAnchor ed1) })

-- | Move the selected lines (or the cursor line) one line up (@dir@ < 0) or
-- down, carrying the cursor and selection with the block. A no-op (and no undo
-- checkpoint) at the top/bottom of the file.
moveLines :: Int -> Editor -> Editor
moveLines dir ed0 = case lineOpBlocked ed0 of
  Just msg -> ed0 { edStatus = msg }
  Nothing ->
    let (a, b) = selLineSpan ed0
        buf0 = edBuffer ed0
    in if (dir < 0 && a == 0) || (dir > 0 && b >= lineCount buf0 - 1)
         then ed0
         else
           let ed1 = beginEdit EKMoveLine ed0
               buf = edBuffer ed1
               shift (Pos l c) = Pos (l + signum dir) c
               buf' =
                 if dir > 0
                   -- Pull the line below the block out and drop it above.
                   then let below = getLine' (b + 1) buf
                            bufA  = fst (deleteRange (Pos b (lineLen b buf))
                                                     (Pos (b + 1) (lineLen (b + 1) buf)) buf)
                        in fst (insertText (Pos a 0) (below <> "\n") bufA)
                   -- Pull the line above the block out and drop it below.
                   else let above = getLine' (a - 1) buf
                            bufA  = fst (deleteRange (Pos (a - 1) 0) (Pos a 0) buf)
                        in fst (insertText (Pos (b - 1) (lineLen (b - 1) bufA))
                                           (T.cons '\n' above) bufA)
               -- clamped: a selection ending at column 0 of the line after
               -- the block has its end on a line 'selLineSpan' excludes, and
               -- shifting that past the last line leaves the document
               keep p = clampPos (shift p) buf'
           in setDesired (afterEdit ed1 { edBuffer = buf'
                                        , edCursor = keep (edCursor ed1)
                                        , edSelAnchor = fmap keep (edSelAnchor ed1) })

-- | Delete the selected lines (or the cursor line) outright (no clipboard —
-- Ctrl+K cuts). The cursor keeps its column on the line that moves up.
deleteLines :: Editor -> Editor
deleteLines ed0 = case lineOpBlocked ed0 of
  Just msg -> ed0 { edStatus = msg }
  Nothing ->
    let ed1 = beginEdit EKOther ed0
        (a, b) = selLineSpan ed1
        buf = edBuffer ed1
        n = lineCount buf
        col = posCol (edCursor ed1)
        buf' | b < n - 1 = fst (deleteRange (Pos a 0) (Pos (b + 1) 0) buf)
             | a > 0     = fst (deleteRange (Pos (a - 1) (lineLen (a - 1) buf))
                                            (Pos b (lineLen b buf)) buf)
             | otherwise = emptyBuffer
        cur = clampPos (Pos a col) buf'
    in setDesired (afterEdit ed1 { edBuffer = buf', edCursor = cur, edSelAnchor = Nothing })

-- | Join the selected lines into one (or the cursor line with the next):
-- trailing/leading whitespace at each seam collapses to a single space, and the
-- cursor lands on the (last) seam.
joinLines :: Editor -> Editor
joinLines ed0 = case lineOpBlocked ed0 of
  Just msg -> ed0 { edStatus = msg }
  Nothing ->
    let (a, b) = selLineSpan ed0
        lastL = lineCount (edBuffer ed0) - 1
        nJoins = min (max 1 (b - a)) (lastL - a)
    in if a >= lastL
         then ed0
         else
           let ed1 = beginEdit EKOther ed0
               go 0 buf cur = (buf, cur)
               go k buf _   = let (buf', cur') = joinOnce a buf in go (k - 1 :: Int) buf' cur'
               (buf2, cur2) = go nJoins (edBuffer ed1) (edCursor ed1)
           in setDesired (afterEdit ed1 { edBuffer = buf2, edCursor = cur2, edSelAnchor = Nothing })

-- Join line l with line l+1, collapsing the seam whitespace to one space
-- (none when either side is empty). Returns the buffer and the seam position.
joinOnce :: Int -> Buffer -> (Buffer, Pos)
joinOnce l buf =
  let cur  = getLine' l buf
      nxt  = getLine' (l + 1) buf
      curR = T.stripEnd cur
      nxtL = T.stripStart nxt
      sep  = if T.null curR || T.null nxtL then "" else " "
      buf1 = fst (deleteRange (Pos l 0) (Pos (l + 1) (T.length nxt)) buf)
      buf2 = fst (insertText (Pos l 0) (curR <> sep <> nxtL) buf1)
  in (buf2, Pos l (T.length curR + T.length sep))

------------------------------------------------------------------------------
-- Toggle comment (Ctrl+/)

-- | Comment or uncomment the selected lines (or the cursor line), using the
-- active file's language syntax. Line-comment languages toggle per line;
-- block-only languages (HTML, CSS…) wrap/unwrap the whole span.
toggleComment :: Editor -> Editor
toggleComment ed0 = case lineOpBlocked ed0 of
  Just msg -> ed0 { edStatus = msg }
  Nothing -> case langForPath (edPath ed0) >>= langComment of
    Nothing -> ed0 { edStatus = "No comment syntax known for this file type" }
    Just (LineComment pfx)    -> toggleLineComments pfx ed0
    Just (BlockComment op cl) -> toggleBlockComment op cl ed0

-- Line comments: if every non-blank line in the span is already commented,
-- uncomment them all; otherwise comment them, aligned at the span's minimum
-- indentation (blank lines are skipped, unless the span is a single line).
toggleLineComments :: Text -> Editor -> Editor
toggleLineComments pfx ed0 =
  let (a, b) = selLineSpan ed0
      lns = [ (i, getLine' i (edBuffer ed0)) | i <- [a .. b] ]
      isBlank = T.null . T.strip
      targets | a == b    = lns
              | otherwise = filter (not . isBlank . snd) lns
      commented t = pfx `T.isPrefixOf` T.stripStart t
  in case targets of
       [] -> ed0
       _ | all (commented . snd) targets && not (all (isBlank . snd) targets) ->
             applyLineEdit (uncommentLine pfx) targets ed0
         | otherwise ->
             let col = minimum [ T.length (T.takeWhile isSpace t) | (_, t) <- targets ]
             in applyLineEdit (commentLine pfx col) targets ed0

-- Rewrite whole lines through an undoable edit; @f@ returns the new line text
-- plus a column-adjustment so the cursor/selection stay on their characters.
applyLineEdit :: (Text -> (Text, Int -> Int)) -> [(Int, Text)] -> Editor -> Editor
applyLineEdit f targets ed0 =
  let ed1 = beginEdit EKOther ed0
      step (buf, adjs) (i, old) =
        let (new, adj) = f old
            buf1 = fst (deleteRange (Pos i 0) (Pos i (T.length old)) buf)
            buf2 = fst (insertText (Pos i 0) new buf1)
        in (buf2, (i, adj) : adjs)
      (buf', adjs) = foldl step (edBuffer ed1, []) targets
      fix p@(Pos l c) = case lookup l adjs of
        Just adj -> clampPos (Pos l (max 0 (adj c))) buf'
        Nothing  -> clampPos p buf'
  in setDesired (afterEdit ed1 { edBuffer = buf'
                               , edCursor = fix (edCursor ed1)
                               , edSelAnchor = fmap fix (edSelAnchor ed1) })

commentLine :: Text -> Int -> Text -> (Text, Int -> Int)
commentLine pfx col t =
  let ins = pfx <> " "
      at = min col (T.length t)
  in ( T.take at t <> ins <> T.drop at t
     , \c -> if c >= at then c + T.length ins else c )

uncommentLine :: Text -> Text -> (Text, Int -> Int)
uncommentLine pfx t =
  let ind = T.length (T.takeWhile isSpace t)
      rest = T.drop ind t
  in if pfx `T.isPrefixOf` rest
       then let afterP = T.drop (T.length pfx) rest
                extra = if T.take 1 afterP == " " then 1 else 0
                n = T.length pfx + extra
            in ( T.take ind t <> T.drop n rest
               , \c -> if c > ind then max ind (c - n) else c )
       else (t, id)

-- Block comments: wrap the span (open before the first line's content, close
-- at the end of the last line), or unwrap it when already wrapped.
toggleBlockComment :: Text -> Text -> Editor -> Editor
toggleBlockComment op cl ed0 =
  let (a, b) = selLineSpan ed0
      buf0 = edBuffer ed0
      firstT = getLine' a buf0
      lastT = getLine' b buf0
      indent = T.length (T.takeWhile isSpace firstT)
      wrapped = op `T.isPrefixOf` T.stripStart firstT && cl `T.isSuffixOf` T.stripEnd lastT
      ed1 = beginEdit EKOther ed0
      buf = edBuffer ed1
      buf' | wrapped =
               let restA = T.drop indent (getLine' a buf)
                   afterOp = T.drop (T.length op) restA
                   extraA = if T.take 1 afterOp == " " then 1 else 0
                   buf1 = fst (deleteRange (Pos a indent)
                                           (Pos a (indent + T.length op + extraA)) buf)
                   lineB = getLine' b buf1
                   endC = T.length (T.stripEnd lineB)
                   startC = endC - T.length cl
                   extraB = if startC > 0 && T.index lineB (startC - 1) == ' ' then 1 else 0
               in fst (deleteRange (Pos b (startC - extraB)) (Pos b endC) buf1)
           | otherwise =
               let buf1 = fst (insertText (Pos b (lineLen b buf)) (" " <> cl) buf)
               in fst (insertText (Pos a indent) (op <> " ") buf1)
  in setDesired (afterEdit ed1 { edBuffer = buf'
                               , edCursor = clampPos (edCursor ed1) buf'
                               , edSelAnchor = fmap (`clampPos` buf') (edSelAnchor ed1) })

------------------------------------------------------------------------------
-- Word completion (Ctrl+Space)

-- Caps that keep a completion press cheap on huge buffers: lines scanned
-- across all open documents, and candidates kept.
maxCompleteLines :: Int
maxCompleteLines = 100000

maxCompleteItems :: Int
maxCompleteItems = 100

completeVisRows :: Int
completeVisRows = 8

-- | Ctrl+Space: complete the identifier prefix before the cursor from the
-- words of every open buffer, nearest occurrences first. A single candidate
-- inserts immediately; several open the popup.
startComplete :: Editor -> Editor
startComplete ed
  | isJust (edCsv ed) || isJust (edImage ed) = ed { edStatus = "Completion works in text view" }
  | edReadOnly ed = ed { edStatus = "File is read-only" }
  | otherwise =
      let Pos l c = edCursor ed
          line = getLine' l (edBuffer ed)
          pre = T.take c line
          plen = T.length (T.takeWhile isWordCh (T.reverse pre))
          start = Pos l (c - plen)
          prefix = T.drop (c - plen) pre
          items = collectCandidates prefix ed
      in case items of
           []  -> ed { edStatus = if T.null prefix then "No words to complete"
                                  else "No completions for \x2018" <> prefix <> "\x2019" }
           [w] -> acceptWord start w ed
           _   -> ed { edComplete = Just (Complete prefix start items 0 0), edStatus = "" }

-- Candidate words with the prefix, from the active buffer (scanning outward
-- from the cursor, so nearby words rank first) then the other open documents.
collectCandidates :: Text -> Editor -> [Text]
collectCandidates prefix ed = go maxCompleteLines Set.empty srcLines []
  where
    buf = edBuffer ed
    Pos cl _ = edCursor ed
    n = lineCount buf
    activeLines = [ getLine' li buf
                  | li <- cl : concat [ [cl - k, cl + k] | k <- [1 .. n] ]
                  , li >= 0, li < n ]
    otherLines = [ ln | d <- edBefore ed ++ edAfter ed, isPlainDoc d
                      , ln <- toList (bufLines (docBuffer d)) ]
    srcLines = activeLines ++ otherLines
    keep w = not (T.null w)
             && (T.null prefix || prefix `T.isPrefixOf` w)
             && w /= prefix
             && not (isDigit (T.head w))
    go _ _ [] acc = reverse acc
    go budget seen (ln : rest) acc
      | budget <= 0 || length acc >= maxCompleteItems = reverse acc
      | otherwise =
          -- 'detach': a candidate is a slice of a document line and can end up
          -- in the popup (and, once accepted, in the buffer) after that document
          -- is closed, pinning its whole file. Words are tiny; copying is free.
          let ws = [ detach w | w <- T.split (not . isWordCh) ln, keep w
                              , not (Set.member w seen) ]
              fresh = nubQuick ws
              seen' = foldr Set.insert seen fresh
          in go (budget - 1) seen' rest (reverse fresh ++ acc)
    nubQuick = foldr (\w acc -> if w `elem` acc then acc else w : acc) []

-- Replace [start .. cursor) with the chosen word (one undo step).
acceptWord :: Pos -> Text -> Editor -> Editor
acceptWord start w ed0 =
  let ed1 = beginEdit EKOther ed0
      buf1 = fst (deleteRange start (edCursor ed1) (edBuffer ed1))
      (buf2, cur2) = insertText start w buf1
  in setDesired (afterEdit ed1 { edBuffer = buf2, edCursor = cur2
                               , edSelAnchor = Nothing, edComplete = Nothing })

closeComplete :: Editor -> Editor
closeComplete ed = ed { edComplete = Nothing }

-- Narrow (or dismiss) the popup after the prefix changed by typing/backspace.
renarrowComplete :: Editor -> Editor
renarrowComplete ed = case edComplete ed of
  Nothing -> ed
  Just cp ->
    let Pos l c = edCursor ed
        startC = posCol (cpStart cp)
    in if posLine (edCursor ed) /= posLine (cpStart cp) || c < startC
         then closeComplete ed
         else
           let prefix = T.take (c - startC) (T.drop startC (getLine' l (edBuffer ed)))
               items = filter (\w -> prefix `T.isPrefixOf` w && w /= prefix) (cpItems cp)
           in if null items
                then closeComplete ed
                else ed { edComplete = Just cp { cpPrefix = prefix, cpItems = items
                                               , cpSel = 0, cpTop = 0 } }

-- | The screen cell @(row, col)@ a buffer position is drawn at in the plain
-- text view (wrapped or scrolled), for anchoring popups at the caret. Not
-- clamped: a position scrolled out of view lands off the text area.
posScreenCell :: Editor -> Pos -> (Int, Int)
posScreenCell ed p@(Pos l s) =
  let lo = computeLayout ed
      line = getLine' l (edBuffer ed)
      tabw = tabWidthOf ed
  in if edWordWrap ed
       then let vrow = visualOffset ed (edTop ed) p
                segs = lineSegs ed l
                (segS, _) = segs !! segIndexOf segs s
            in ( loTextTop lo + vrow
               , loTextLeft lo + colToDisplay tabw s line - colToDisplay tabw segS line )
       else ( loTextTop lo + (l - edTop ed)
            , loTextLeft lo + colToDisplay tabw s line - edLeft ed )

-- | Popup geometry @(top, left, height, width)@, anchored under the prefix
-- start (above it when there's no room below). Shared with mouse hit-testing.
completeGeom :: Editor -> Complete -> (Int, Int, Int, Int)
completeGeom ed cp =
  let lo = computeLayout ed
      (row, colBase) = posScreenCell ed (cpStart cp)
      h = min completeVisRows (length (cpItems cp))
      w = min (max 12 (2 + maximum (1 : map textCells (take 50 (cpItems cp)))))
              (max 12 (loCols lo - 2))
      below = row + 1
      top | below + h <= loTextTop lo + loTextHeight lo = below
          | otherwise = max (loTextTop lo) (row - h)
      left = max 0 (min colBase (loCols lo - w))
  in (top, left, h, w)
