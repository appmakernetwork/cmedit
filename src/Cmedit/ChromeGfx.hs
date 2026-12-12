{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
-- | Pure/ST graphical UI chrome rasteriser for Kitty Full Graphics Mode
-- (plan 0049 Phase 2).
--
-- Renders the editor's surrounding UI chrome in CMeDit Fine ("Cmedit.FineFont")
-- plus crisp vector file icons ("Cmedit.Icons") and anti-aliased rounded
-- shapes ("Cmedit.GlyphCache"), matching the exact cell geometry of
-- "Cmedit.Editor" / "Cmedit.Render" so mouse hit-testing never disagrees:
--
-- * Menu bar (active pill, mnemonic underline when focused, bottom hairline)
-- * Status bar (anti-aliased modified dot, filename, status/diagnostic message,
--   right-aligned clickable zones including zoom percentage)
-- * Hint bar (rounded keycap pills + labels)
-- * Explorer sidebar (header bar with folder icon + collapse/close buttons,
--   per-row content-addressed tree strips with disclosure triangles, mini
--   vector file-type icons, CMeDit Fine filenames, status dots, file sizes,
--   and a 1 px vertical divider; plus collapsed strip)
-- * Vertical and horizontal scrollbars (smooth rounded capsule thumbs tracking
--   sub-cell pixel scroll offsets)
-- * Floating popups at @z = 2@ (menu-bar dropdowns and context menus via
--   'FineFont.MenuSpec' + cached backdrop/drop-shadow; autocomplete popup
--   with bold matched prefix and selection pill)
module Cmedit.ChromeGfx
  ( maxChromePixels
  , renderTools, withPixelMenu, Modal, ModalSpec, modalFrame, renderModal
    -- * Specs (content-addressed cache keys)
  , ChromeKey(..)
  , MenuBarSlot(..)
  , MenuBarSpec(..)
  , StatusBarSpec(..)
  , HintItemSpec(..)
  , HintBarSpec(..)
  , ExplorerHdrSpec(..)
  , ExplorerRowSpec(..)
  , ExplorerEmptySpec(..)
  , ExplorerCollapsedSpec(..)
  , ScrollBarSpec(..)
  , CompletePopupSpec(..)
    -- * Spec builders from Editor state
  , buildMenuBarSpec
  , buildStatusBarSpec
  , buildHintBarSpec
  , buildExplorerSpecs, buildPanelSpecs
  , buildVScrollSpec
  , buildHScrollSpec
  , buildDropdownMenuSpec
  , buildTextCtxMenuSpec
  , buildCompleteSpec
    -- * Pure/ST rasterisers sharing 'FineCache'
  , renderChromeKey
  , renderCompletePopup
  ) where

import Control.Monad (forM_, when, guard)
import qualified Data.Array as A
import qualified Data.Map.Strict as M
import qualified Cmedit.Search as S
import qualified Cmedit.QuickOpen as Q
import qualified Cmedit.Definition as Def
import Cmedit.DirView (DirView(..))
import Cmedit.DirNav (PathField(..))
import Cmedit.HelpCard (helpRuns, helpCanvasH)
import Cmedit.About (aboutCanvasH, aboutFrameCells)
import Cmedit.ConfigFile (cfgTextRender)
import Cmedit.Dialog (Dialog(..), DialogKind(..), Field(..), Choice(..), focusedChoice, focusedButton)
import Cmedit.Font (glyphForChar, glyphAdvance, fontUnitsPerEm)
import Cmedit.TextStrip (textFaceIds, maxFallbackFaces, TextFaceSet(..), RowStripKey(..), StripCursor(..), buildRowStripKey, buildSurfaceRowStripKey, builtinTextFaces, emptyTextFaceCache, textMetrics, renderRowStrip)
import Cmedit.VecView (imageRGBA)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (elemIndex, foldl', mapAccumL, nub)
import Data.Maybe (fromMaybe, isJust, isNothing)
import qualified Data.Text as T
import Data.Word (Word8)
import Foreign.Ptr (Ptr)

import Cmedit.Browser (Browser(..), FileNode(..))
import qualified Cmedit.Browser as Br
import Cmedit.Workshop (workshopAtlas)
import Cmedit.Image (scaleRGBA)
import Cmedit.DirOverlay (termRGB)
import Cmedit.Editor
  ( Complete(..), CtxEntry(..), CtxMenu(..), Editor(..), FileMark(..), Focus(..)
  , searchRegion, searchFieldValueCol, SearchCtl(..), pathCandGeom
  , DRow(..), dialogGeom, dialogRows, dialogScroll, choiceControlCols, choiceDropdown, browserBox, quickOpenGeom, defPickGeom
  , Hint(..), Layout(..), activeDocName, completeGeom, computeLayout, ctxMenuGeom
  , activePicture, pageStripOn, chromeOverlayActive, imageEditable, dropdownGeom, entriesFor, explorerCloseCol, explorerDropRow
  , explorerCollapseCol, explorerRootName, explorerTreeHeight, fileCount
  , fileIndex, fileMarkFor, hScrollBarInfo, hintItems, hintLayout, maxOpenBytes
  , menuBarSlots, resolvedTheme, scrollBarInfo, shortSize, sizeLabelThreshold
  , statusRightInfo, textGfxGeom, TextGfxGeom(..), proseMetricsFor, proseLineTotalHeight )
import qualified Cmedit.FileOps as FO
import Cmedit.FineFont
  ( FineCache(..), MenuRow(..), MenuSpec(..), Placed(..), blendRGB, blitPlaced
  , blitRoundedRect, cacheForPpem, collectMissingGids, fineBoldFont, fineCovers
  , fineFont, labelPpem, maxMenuPixels, placeRunWithWidth, populateMissing
  , populateMissingBold, rowBaseline )
import Cmedit.GlyphCache
  ( SingleMaskCache(..), singleCacheFor, populateSingleMissing, blitGlyphMaskClipped
  , blitRgbaClipped, drawFilledCircleRGBA, drawRoundedRectRGBA, fillRGBA
  , fillRectRGBA, fitsPixelCap )
import Cmedit.ImageEdit (TextControl(..), LetterAlign(..), textControlActive, AnnoPrefs(..), Rgb(..), TbItem(..), paletteRects, paletteWidth, colourHSV, spectrumColour, slotColour, Tool(..), ColourSlot(..))
import Cmedit.Icons (IconKind(..), iconKindFor, iconImage)
import Cmedit.Menu (Menu(..), MenuEntry(..), MenuState(..), parseMnemonic)
import Cmedit.Render (FileKind(..), Theme(..), Screen(..), renderEditor, fieldValueWidth, statusMessage, fileKind, fileKindStyle, isDarkTheme, themeFor)
import Cmedit.TextBuffer (lineCount)
import Cmedit.ProseStrip (ProseMetrics(..), ProseLineKind(..), isMarkdownPath, proseLineHeight, proseLineKind)
import Cmedit.TextBuffer (getLine')
import Cmedit.Types (Color(..), Style(..), Cell(..), attrBold, attrNone)
import Cmedit.Width (strCells, textCells, takeCells)

-- | Maximum pixel area for any single chrome strip/bar (1 MP).
maxChromePixels :: Int
maxChromePixels = 1024 * 1024

type RGB8 = (Word8, Word8, Word8)

------------------------------------------------------------------------------
-- Content-addressed chrome keys

data MenuBarSlot = MenuBarSlot
  { mbsCol      :: !Int
  , mbsTitle    :: !String
  , mbsMnemIdx  :: !(Maybe Int)
  , mbsActive   :: !Bool
  } deriving (Eq, Ord, Show)

data MenuBarSpec = MenuBarSpec
  { mbW        :: !Int
  , mbH        :: !Int
  , mbCw       :: !Int
  , mbCh       :: !Int
  , mbPpem     :: !Int
  , mbBg       :: !RGB8
  , mbFg       :: !RGB8
  , mbActBg    :: !RGB8
  , mbActFg    :: !RGB8
  , mbBorder   :: !RGB8
  , mbShowMnem :: !Bool
  , mbSlots    :: ![MenuBarSlot]
  } deriving (Eq, Ord, Show)

data StatusBarSpec = StatusBarSpec
  { sbW        :: !Int
  , sbH        :: !Int
  , sbCw       :: !Int
  , sbCh       :: !Int
  , sbPpem     :: !Int
  , sbBg       :: !RGB8
  , sbFg       :: !RGB8
  , sbKeyFg    :: !RGB8
  , sbBorder   :: !RGB8
  , sbModified :: !Bool
  , sbDotCol   :: !RGB8
  , sbLeftText :: !String
  , sbMsgCol   :: !Int
  , sbMsgText  :: !String
  , sbRightCol :: !Int
  , sbRightTxt :: !String
  } deriving (Eq, Ord, Show)

data HintItemSpec = HintItemSpec
  { hiCol   :: !Int
  , hiKey   :: !String
  , hiLabel :: !String
  } deriving (Eq, Ord, Show)

data HintBarSpec = HintBarSpec
  { hbW      :: !Int
  , hbH      :: !Int
  , hbCw     :: !Int
  , hbCh     :: !Int
  , hbPpem   :: !Int
  , hbBg     :: !RGB8
  , hbFg     :: !RGB8
  , hbKeyBg  :: !RGB8
  , hbKeyFg  :: !RGB8
  , hbItems  :: ![HintItemSpec]
  } deriving (Eq, Ord, Show)

data ExplorerHdrSpec = ExplorerHdrSpec
  { ehW        :: !Int
  , ehH        :: !Int
  , ehCw       :: !Int
  , ehCh       :: !Int
  , ehPpem     :: !Int
  , ehBg       :: !RGB8
  , ehFg       :: !RGB8
  , ehDivCol   :: !RGB8
  , ehTitle    :: !String
  , ehCollCol  :: !Int
  , ehCloseCol :: !Int
  } deriving (Eq, Ord, Show)

data ExplorerRowSpec = ExplorerRowSpec
  { erW        :: !Int
  , erH        :: !Int
  , erCw       :: !Int
  , erCh       :: !Int
  , erPpem     :: !Int
  , erBg       :: !RGB8
  , erSelPill  :: !(Maybe RGB8)
  , erFg       :: !RGB8
  , erBold     :: !Bool
  , erDivCol   :: !RGB8
  , erIndent   :: !Int
  , erIsDir    :: !Bool
  , erExpanded :: !Bool
  , erIcon     :: !IconKind
  , erName     :: !String
  , erSize     :: !String
  , erSizeFg   :: !RGB8
  , erBadge    :: !Int     -- ^ 0 = none, 1 = modified dot, 2 = disk diamond
  , erBadgeCol :: !RGB8
  } deriving (Eq, Ord, Show)

data ExplorerEmptySpec = ExplorerEmptySpec
  { eeW      :: !Int
  , eeH      :: !Int
  , eeBg     :: !RGB8
  , eeDivCol :: !RGB8
  } deriving (Eq, Ord, Show)

data ExplorerCollapsedSpec = ExplorerCollapsedSpec
  { ecW      :: !Int
  , ecH      :: !Int
  , ecCw     :: !Int
  , ecCh     :: !Int
  , ecPpem   :: !Int
  , ecBg     :: !RGB8
  , ecFg     :: !RGB8
  , ecDivCol :: !RGB8
  } deriving (Eq, Ord, Show)

data ScrollBarSpec = ScrollBarSpec
  { scW          :: !Int
  , scH          :: !Int
  , scVertical   :: !Bool
  , scTrackBg    :: !RGB8
  , scThumbCol   :: !RGB8
  , scThumbStart :: !Int
  , scThumbLen   :: !Int
  } deriving (Eq, Ord, Show)

-- | Unified content-addressed key for all non-popup chrome pieces.
data ChromeKey
  = CkMenuBar !MenuBarSpec
  | CkStatusBar !StatusBarSpec
  | CkHintBar !HintBarSpec
  | CkExpHdr !ExplorerHdrSpec
  | CkExpRow !ExplorerRowSpec
  | CkExpEmpty !ExplorerEmptySpec
  | CkExpCollapsed !ExplorerCollapsedSpec
  | CkPanel !ModalSpec
  | CkScrollBar !ScrollBarSpec
  deriving (Eq, Ord, Show)

-- | Autocomplete popup rendered at @z = 2@ with bold matched prefix and
-- rounded selection pill.
data CompletePopupSpec = CompletePopupSpec
  { cpW        :: !Int
  , cpH        :: !Int
  , cpCw       :: !Int
  , cpCh       :: !Int
  , cpPpem     :: !Int
  , cpCardBg   :: !RGB8
  , cpTextFg   :: !RGB8
  , cpSelBg    :: !RGB8
  , cpSelFg    :: !RGB8
  , cpBorder   :: !RGB8
  , cpPrefixN  :: !Int
  , cpSelIdx   :: !Int
  , cpItemsTxt :: ![String]
  } deriving (Eq, Ord, Show)

------------------------------------------------------------------------------
-- Spec builders

resolveThemeStyle :: Theme -> (Bool -> Color -> RGB8) -> Style -> (RGB8, RGB8)
resolveThemeStyle th res st0 =
  let st = case thRemap th of
             Nothing -> st0
             Just f  -> f st0
  in (res True (styleFg st), res False (styleBg st))

-- | Build menu-bar graphical spec if 'edShowMenu' is on and Fine covers all
-- menu titles.
buildMenuBarSpec
  :: Editor -> Layout -> (Int, Int) -> IM.IntMap RGB8 -> Maybe RGB8
  -> Maybe ((Int, Int, Int, Int), ChromeKey)
buildMenuBarSpec ed lo (cw, ch) pal termBg
  | not (edShowMenu ed) || loCols lo <= 0 = Nothing
  | not (fitsPixelCap maxChromePixels (loCols lo * cw) ch) = Nothing
  | otherwise =
      let tn   = resolvedTheme ed
          th   = themeFor tn
          res  = termRGB (isDarkTheme tn) pal termBg
          (fg, bg)       = resolveThemeStyle th res (thMenuBar th)
          (actFg, actBg) = resolveThemeStyle th res (thMenuActive th)
          border         = blendRGB bg fg 18 100
          focused        = edFocus ed == FMenu
          slots =
            [ let (disp, mIdx) = parseMnemonic (menuTitle m)
              in MenuBarSlot col (T.unpack disp) (if mIdx >= 0 then Just mIdx else Nothing) (focused && msMenuIx (edMenu ed) == i)
            | (i, col, m) <- menuBarSlots ed ]
          ok = all (fineCovers . mbsTitle) slots
          spec = MenuBarSpec
            { mbW        = loCols lo * cw
            , mbH        = ch
            , mbCw       = cw
            , mbCh       = ch
            , mbPpem     = labelPpem ch
            , mbBg       = bg
            , mbFg       = fg
            , mbActBg    = actBg
            , mbActFg    = actFg
            , mbBorder   = border
            , mbShowMnem = focused
            , mbSlots    = slots
            }
      in if ok then Just ((loMenuRow lo, 0, loCols lo, 1), CkMenuBar spec) else Nothing

-- | Build status-bar graphical spec if 'edShowStatus' is on and Fine covers
-- all displayed text.
buildStatusBarSpec
  :: Editor -> Layout -> (Int, Int) -> IM.IntMap RGB8 -> Maybe RGB8
  -> Maybe ((Int, Int, Int, Int), ChromeKey)
buildStatusBarSpec ed lo (cw, ch) pal termBg
  | not (edShowStatus ed) || loCols lo <= 0 = Nothing
  | not (fitsPixelCap maxChromePixels (loCols lo * cw) ch) = Nothing
  | otherwise =
      let cols = loCols lo
          tn   = resolvedTheme ed
          th   = themeFor tn
          res  = termRGB (isDarkTheme tn) pal termBg
          (fg, bg)     = resolveThemeStyle th res (thStatus th)
          (keyFg, _)   = resolveThemeStyle th res (thStatusKey th)
          border       = blendRGB bg fg 18 100
          name = maybe (activeDocName ed) shortBasename (edPath ed)
          ro   = if edReadOnly ed && not (imageEditable ed) then " [RO]" else ""
          tabs = if fileCount ed > 1
                   then "[" ++ show (fileIndex ed) ++ "/" ++ show (fileCount ed) ++ "] "
                   else ""
          leftTxt = tabs ++ name ++ ro
          leftCells = 3 + strCells leftTxt -- " ● " or "   "
          rightTxt = fst (statusRightInfo ed)
          rightCol = max 0 (cols - strCells rightTxt)
          rawStatus = statusMessage ed
          msgStart = leftCells + 2
          room = max 0 (cols - strCells rightTxt - 2 - msgStart)
          shownMsg
            | null rawStatus = ""
            | strCells rawStatus <= room = rawStatus
            | room <= 1 = ""
            | otherwise = takeCells (room - 1) rawStatus ++ "\x2026"
          ok = fineCovers leftTxt && fineCovers shownMsg && fineCovers rightTxt
          spec = StatusBarSpec
            { sbW        = cols * cw
            , sbH        = ch
            , sbCw       = cw
            , sbCh       = ch
            , sbPpem     = labelPpem ch
            , sbBg       = bg
            , sbFg       = fg
            , sbKeyFg    = keyFg
            , sbBorder   = border
            , sbModified = edModified ed
            , sbDotCol   = keyFg
            , sbLeftText = leftTxt
            , sbMsgCol   = msgStart
            , sbMsgText  = shownMsg
            , sbRightCol = rightCol
            , sbRightTxt = rightTxt
            }
      in if ok then Just ((loStatusRow lo, 0, cols, 1), CkStatusBar spec) else Nothing
  where
    shortBasename = reverse . takeWhile (/= '/') . reverse

-- | Build hint-bar graphical spec when 'edShowHints' is enabled.
buildHintBarSpec
  :: Editor -> Layout -> (Int, Int) -> IM.IntMap RGB8 -> Maybe RGB8
  -> Maybe ((Int, Int, Int, Int), ChromeKey)
buildHintBarSpec ed lo (cw, ch) pal termBg
  | not (edShowHints ed) || loCols lo <= 0 = Nothing
  | not (fitsPixelCap maxChromePixels (loCols lo * cw) ch) = Nothing
  | otherwise =
      let cols = loCols lo
          tn   = resolvedTheme ed
          th   = themeFor tn
          res  = termRGB (isDarkTheme tn) pal termBg
          (fg, bg)       = resolveThemeStyle th res (thHint th)
          (keyFg, keyBg) = resolveThemeStyle th res (thHintKey th)
          items =
            [ HintItemSpec c (hintKey h) (hintLabel h)
            | (c, _, h) <- hintLayout cols (hintItems ed) ]
          ok = all (\it -> fineCovers (hiKey it) && fineCovers (hiLabel it)) items
          spec = HintBarSpec
            { hbW     = cols * cw
            , hbH     = ch
            , hbCw    = cw
            , hbCh    = ch
            , hbPpem  = max 8 (labelPpem ch - 1)
            , hbBg    = bg
            , hbFg    = fg
            , hbKeyBg = blendRGB bg keyBg 40 100
            , hbKeyFg = keyFg
            , hbItems = items
            }
      in if ok then Just ((loHintRow lo, 0, cols, 1), CkHintBar spec) else Nothing

-- | Build explorer sidebar graphical specs (header + per-row tree strips +
-- empty rows, or collapsed strip) when the workspace explorer is open.
buildExplorerSpecs
  :: Editor -> Layout -> (Int, Int) -> IM.IntMap RGB8 -> Maybe RGB8
  -> [((Int, Int, Int, Int), ChromeKey)]
buildExplorerSpecs ed lo (cw, ch) pal termBg
  | isNothing (edExplorer ed) || loContentLeft lo <= 0 || loTextHeight lo <= 0 = []
  | edExpCollapsed ed =
      let cl   = loContentLeft lo
          ptop = loTextTop lo
          ph   = loTextHeight lo
          wPx  = cl * cw
          hPx  = ph * ch
          tn   = resolvedTheme ed
          th   = themeFor tn
          res  = termRGB (isDarkTheme tn) pal termBg
          (fg, bg) = resolveThemeStyle th res (thText th)
          divCol   = blendRGB bg fg 22 100
      in if fitsPixelCap maxChromePixels wPx hPx
           then [((ptop, 0, cl, ph), CkExpCollapsed (ExplorerCollapsedSpec wPx hPx cw ch (labelPpem ch) bg fg divCol))]
           else []
  | otherwise =
      let cl       = loContentLeft lo
          ptop     = loTextTop lo
          wPx      = cl * cw
          tn       = resolvedTheme ed
          th       = themeFor tn
          res      = termRGB (isDarkTheme tn) pal termBg
          (txtFg, txtBg) = resolveThemeStyle th res (thText th)
          (hdrFg, hdrBg) = resolveThemeStyle th res (thMenuBar th)
          divCol   = blendRGB txtBg txtFg 20 100
          collCol  = explorerCollapseCol lo
          closeCol = explorerCloseCol lo
          titleStr = takeCells (max 0 (collCol - 2)) (explorerRootName ed)
          hdrEntry
            | fitsPixelCap maxChromePixels wPx ch && fineCovers titleStr =
                [((ptop, 0, cl, 1), CkExpHdr (ExplorerHdrSpec wPx ch cw ch (labelPpem ch) hdrBg hdrFg divCol titleStr collCol closeCol))]
            | otherwise = []
          treeRows = case edExplorer ed of
            Nothing -> []
            Just br ->
              let treeTop = ptop + 1
                  vh      = explorerTreeHeight ed
                  focused = edFocus ed == FExplorer
                  allRows = Br.visibleRows br
                  shown   = take vh (drop (brTop br) allRows)
                  selSty  = if focused
                              then Style BrightWhite Blue attrNone
                              else Style BrightWhite BrightBlack attrNone
                  (selFg, selBg) = resolveThemeStyle th res selSty
                  mkTreeRow (i, (depth, node)) =
                    let r      = treeTop + i
                        idx    = brTop br + i
                        isSel  = idx == brSelected br
                        isDir  = fnIsDir node
                        path   = fnPath node
                        kind   = if isDir then FKPlain else fileKind path
                        fmk    = if isDir then Nothing else fileMarkFor ed path
                        open   = isJust fmk
                        modi   = maybe False fmModified fmk
                        disk   = maybe False fmDiskChanged fmk
                        active = maybe False fmActive fmk
                        tooBig = not isDir && maybe False (> maxOpenBytes) (fnSize node)
                        nameStr = T.unpack (fnName node) ++ (if isDir then "/" else "")
                        -- a cut name (plan 0050), as the cell explorer
                        -- draws it ('Cmedit.Render.drawExplorerPanel'):
                        -- reachable, a cut made in the folder view stays
                        -- on the clipboard when a text file comes to the
                        -- front. The drop-target pill is not reachable
                        -- today (a file drag starts only on a folder-view
                        -- tile, and with the folder view in front this
                        -- explorer is drawn in cells); it costs one
                        -- comparison with no drag and keeps the two
                        -- explorers from diverging should a drag ever
                        -- start elsewhere.
                        dropRow = explorerDropRow ed == Just idx
                        cut     = not (fnParent node) && FO.clipIsCut (edFileClip ed) path
                        (dropFg, dropBg) = resolveThemeStyle th res (thFindMatch th)
                        nameSty
                          | isSel  = selSty
                          | tooBig = Style BrightBlack Default attrNone
                          | isDir  = Style Blue Default attrBold
                          | active = Style BrightWhite Default attrBold
                          | modi   = Style Yellow Default attrNone
                          | open   = Style BrightWhite Default attrNone
                          | otherwise = fileKindStyle th kind
                        (nFg, _) = resolveThemeStyle th res nameSty
                        sizeStr = case fnSize node of
                          Just sz | not isDir && sz >= sizeLabelThreshold -> shortSize sz
                          _ -> ""
                        sizeSty | isSel  = selSty
                                | tooBig = Style Red Default attrNone
                                | otherwise = Style BrightBlack Default attrNone
                        (szFg, _) = resolveThemeStyle th res sizeSty
                        (badge, badgeSty)
                          | disk = (2, if isSel then selSty else Style Cyan Default attrNone)
                          | modi = (1, if isSel then selSty else Style Yellow Default attrNone)
                          | otherwise = (0, thText th)
                        (bCol, _) = resolveThemeStyle th res badgeSty
                        ic = iconKindFor path isDir
                        spec = ExplorerRowSpec
                          { erW        = wPx
                          , erH        = ch
                          , erCw       = cw
                          , erCh       = ch
                          , erPpem     = max 8 (labelPpem ch - 1)
                          , erBg       = txtBg
                          , erSelPill  = if dropRow then Just dropBg else if isSel then Just selBg else Nothing
                          , erFg       = let fg0 | dropRow = dropFg
                                                 | isSel   = selFg
                                                 | otherwise = nFg
                                         in if cut && not dropRow
                                              then blendRGB fg0 (if isSel then selBg else txtBg) 55 100
                                              else fg0
                          , erBold     = isDir || (active && not dropRow)
                          , erDivCol   = divCol
                          , erIndent   = depth
                          , erIsDir    = isDir
                          , erExpanded = fnExpanded node
                          , erIcon     = ic
                          , erName     = nameStr
                          , erSize     = sizeStr
                          , erSizeFg   = szFg
                          , erBadge    = badge
                          , erBadgeCol = bCol
                          }
                    in if fitsPixelCap maxChromePixels wPx ch && fineCovers nameStr && fineCovers sizeStr
                         then Just ((r, 0, cl, 1), CkExpRow spec)
                         else Nothing
                  populated = [ e | pair <- zip [0 ..] shown, Just e <- [mkTreeRow pair] ]
                  emptySpec = CkExpEmpty (ExplorerEmptySpec wPx ch txtBg divCol)
                  empties   = [ ((treeTop + i, 0, cl, 1), emptySpec)
                              | i <- [length shown .. vh - 1]
                              , fitsPixelCap maxChromePixels wPx ch ]
              in populated ++ empties
      in hdrEntry ++ treeRows

-- | Build vertical scrollbar graphical spec when visible, tracking exact
-- sub-cell pixel scroll offset when smooth-scrolling.
buildVScrollSpec
  :: Editor -> Layout -> (Int, Int) -> IM.IntMap RGB8 -> Maybe RGB8
  -> Maybe ((Int, Int, Int, Int), ChromeKey)
buildVScrollSpec ed _lo (cw, ch) pal termBg = do
  (col, top, h, total0, win0) <- scrollBarInfo ed
  let wPx = cw
      hPx = h * ch
  if not (fitsPixelCap maxChromePixels wPx hPx) || total0 <= 0
    then Nothing
    else
      let tn  = resolvedTheme ed
          th  = themeFor tn
          res = termRGB (isDarkTheme tn) pal termBg
          (_, textBg) = resolveThemeStyle th res (thText th)
          (sbFg, _)   = resolveThemeStyle th res (thScrollbar th)
          trackBg     = blendRGB textBg sbFg 8 100
          thumbCol    = blendRGB textBg sbFg 45 100
          -- Incorporate smooth sub-cell pixel scroll offset (and exact
          -- variable-height Prose View line heights for moderate files).
          (totalPx, winPx, viewPx) = case (proseMetricsFor ed, textGfxGeom ed) of
            (Just pm, Just g) ->
              let buf   = edBuffer ed
                  nL    = lineCount buf
                  vp    = max 1 (tggVpHPx g)
                  topL  = max 0 (min (max 0 (nL - 1)) (edTop ed))
                  isMd  = isMarkdownPath (edPath ed)
                  -- Sum exact heights for <= 2000 unwrapped lines (or <= 300 wrapped lines);
                  -- fall back to O(1) pmBaseH estimate on huge buffers.
                  (tot, topPx)
                    | not (edWordWrap ed) && nL <= 2000 =
                        let go !i !inF !accTot !accTop
                              | i >= nL = (max 1 accTot, accTop)
                              | otherwise =
                                  let ln   = getLine' i buf
                                      kind = proseLineKind isMd inF ln
                                      lh   = proseLineHeight pm kind
                                      inF' = if kind == PlFenceDelim then not inF else inF
                                      accTop' = if i < topL then accTop + lh else accTop
                                  in go (i + 1) inF' (accTot + lh) accTop'
                        in go 0 False 0 0
                    | edWordWrap ed && nL <= 300 =
                        let go !i !inF !accTot !accTop
                              | i >= nL = (max 1 accTot, accTop)
                              | otherwise =
                                  let ln   = getLine' i buf
                                      kind = proseLineKind isMd inF ln
                                      lh   = proseLineTotalHeight ed pm isMd i inF
                                      inF' = if kind == PlFenceDelim then not inF else inF
                                      accTop' = if i < topL then accTop + lh else accTop
                                  in go (i + 1) inF' (accTot + lh) accTop'
                        in go 0 False 0 0
                    | otherwise =
                        let bh = max 1 (pmBaseH pm)
                        in (max 1 (nL * bh), topL * bh)
                  wp = max 0 (min (max 0 (tot - vp)) (topPx + max 0 (edScrollPx ed)))
              in (tot, wp, vp)
            (Nothing, Just g) | not (edWordWrap ed) ->
              let lh  = max 1 (tggCh g)
                  tot = max 1 (lineCount (edBuffer ed) * lh)
                  vp  = max 1 (tggVpHPx g)
                  wp  = max 0 (min (max 0 (tot - vp)) (edTop ed * lh + edScrollPx ed))
              in (tot, wp, vp)
            _ -> (max 1 total0, max 0 win0, max 1 h)
          thumbLen = max (max 12 ch) (min hPx ((hPx * viewPx) `div` max 1 totalPx))
          avail    = max 0 (hPx - thumbLen)
          maxWin   = max 1 (totalPx - viewPx)
          thumbTop = if avail <= 0 then 0 else (avail * min maxWin winPx) `div` maxWin
          spec = ScrollBarSpec wPx hPx True trackBg thumbCol thumbTop thumbLen
      in Just ((top, col, 1, h), CkScrollBar spec)

-- | Build horizontal scrollbar graphical spec when visible.
buildHScrollSpec
  :: Editor -> Layout -> (Int, Int) -> IM.IntMap RGB8 -> Maybe RGB8
  -> Maybe ((Int, Int, Int, Int), ChromeKey)
buildHScrollSpec ed _lo (cw, ch) pal termBg = do
  (row, leftCol, w, total, win) <- hScrollBarInfo ed
  let wPx = w * cw
      hPx = ch
  if not (fitsPixelCap maxChromePixels wPx hPx) || total <= w
    then Nothing
    else
      let tn  = resolvedTheme ed
          th  = themeFor tn
          res = termRGB (isDarkTheme tn) pal termBg
          (_, textBg) = resolveThemeStyle th res (thText th)
          (sbFg, _)   = resolveThemeStyle th res (thScrollbar th)
          trackBg     = blendRGB textBg sbFg 8 100
          thumbCol    = blendRGB textBg sbFg 45 100
          thumbLen    = max (max 16 (2 * cw)) (min wPx ((wPx * w) `div` max 1 total))
          avail       = max 0 (wPx - thumbLen)
          maxWin      = max 1 (total - w)
          thumbStart  = if avail <= 0 then 0 else (avail * min maxWin win) `div` maxWin
          spec = ScrollBarSpec wPx hPx False trackBg thumbCol thumbStart thumbLen
      in Just ((row, leftCol, w, 1), CkScrollBar spec)

------------------------------------------------------------------------------
-- Floating graphical popups (z = 2)

-- Only keep a picture under a menu when the same spec builder that
-- supplies the popup accepts its size and every label. Colours do not
-- affect eligibility. This flag lives on the rendering copy only.
withPixelMenu :: Editor -> Editor
withPixelMenu ed
  | edFocus ed /= FMenu && isNothing (edCtxMenu ed) = ed
  | Just px <- edCellPx ed, chromeOverlayActive ed
  , isJust (activePicture ed) || pageStripOn ed =
      let covered = case edCtxMenu ed of
            Just _ -> isJust (buildTextCtxMenuSpec ed px IM.empty Nothing)
            Nothing -> not (msOpen (edMenu ed)) || isJust (buildDropdownMenuSpec ed px IM.empty Nothing)
      in ed { edPixelMenu = covered }
  | otherwise = ed

-- | Build a 'MenuSpec' for the open menu-bar dropdown, sharing 'FineFont's
-- rounded-card + cached drop-shadow renderer.
buildDropdownMenuSpec
  :: Editor -> (Int, Int) -> IM.IntMap RGB8 -> Maybe RGB8
  -> Maybe ((Int, Int, Int, Int), MenuSpec)
buildDropdownMenuSpec ed (cw, ch) pal termBg
  | edFocus ed /= FMenu || not (msOpen (edMenu ed)) = Nothing
  | otherwise =
      let (rows, cols) = edSize ed
          ms = edMenu ed
          entries = entriesFor ed (msMenuIx ms)
          (y0, x0, h0, innerW) = dropdownGeom ed
          wCells = min (cols - max 0 x0) (innerW + 2)
          hCells = min (rows - max 0 y0) h0
          wPx = wCells * cw
          hPx = hCells * ch
          tn   = resolvedTheme ed
          th   = themeFor tn
          dark = isDarkTheme tn
          res  = termRGB dark pal termBg
          (textFg, cardBg) = resolveThemeStyle th res (thMenuItem th)
          (accelFg, _)     = resolveThemeStyle th res (thMenuAccel th)
          (selFg, selBg)   = resolveThemeStyle th res (thMenuSel th)
          borderCol = blendRGB cardBg textFg 22 100
          sepCol    = blendRGB cardBg textFg 14 100
          shadowA   = if dark then 115 else 56
          vis = max 0 (hCells - 2)
          mkRow (j, e) = case e of
            MESep -> MenuSep
            MEItem lbl accel _ ->
              let (disp, _) = parseMnemonic lbl
              in MenuItem (T.unpack disp) (T.unpack accel) (msItemIx ms == j)
          mRows = map mkRow (zip [0 .. vis - 1] entries)
          ok = wCells >= 3 && hCells >= 3
                 && fitsPixelCap maxMenuPixels wPx hPx
                 && all rowCovered mRows
          spec = MenuSpec
            { msW          = wPx
            , msH          = hPx
            , msCellW      = cw
            , msCellH      = ch
            , msPpem       = labelPpem ch
            , msBg         = Nothing
            , msCardBg     = cardBg
            , msTextFg     = textFg
            , msAccelFg    = accelFg
            , msSelBg      = selBg
            , msSelFg      = selFg
            , msBorder     = borderCol
            , msSep        = sepCol
            , msShadowA    = shadowA
            , msScrollUp   = False
            , msScrollDown = False
            , msRows       = mRows
            }
      in if ok then Just ((max 0 y0, max 0 x0, wCells, hCells), spec) else Nothing

-- | Build a 'MenuSpec' for a right-click context menu in the plain-text editor
-- or explorer sidebar (reusing 'FineFont's rounded card + drop shadow).
buildTextCtxMenuSpec
  :: Editor -> (Int, Int) -> IM.IntMap RGB8 -> Maybe RGB8
  -> Maybe ((Int, Int, Int, Int), MenuSpec)
buildTextCtxMenuSpec ed (cw, ch) pal termBg = do
  cm <- edCtxMenu ed
  let (rows, cols) = edSize ed
      (y0, x0, h0, innerW) = ctxMenuGeom ed cm
      wCells = min (cols - max 0 x0) (innerW + 2)
      hCells = min (rows - max 0 y0) h0
      wPx = wCells * cw
      hPx = hCells * ch
      tn   = resolvedTheme ed
      th   = themeFor tn
      dark = isDarkTheme tn
      res  = termRGB dark pal termBg
      (textFg, cardBg) = resolveThemeStyle th res (thMenuItem th)
      (accelFg, _)     = resolveThemeStyle th res (thMenuAccel th)
      (selFg, selBg)   = resolveThemeStyle th res (thMenuSel th)
      borderCol = blendRGB cardBg textFg 22 100
      sepCol    = blendRGB cardBg textFg 14 100
      shadowA   = if dark then 115 else 56
      es  = cxEntries cm
      n   = length es
      vis = max 0 (hCells - 2)
      top = max 0 (min (max 0 (n - vis)) (cxTop cm))
      mkRow (idx, e) = case e of
        CtxSep -> MenuSep
        CtxItem lbl hint _ -> MenuItem (T.unpack lbl) (T.unpack hint) (cxSel cm == idx)
      mRows = map mkRow (zip [top ..] (take vis (drop top es)))
      ok = wCells >= 3 && hCells >= 3
             && fitsPixelCap maxMenuPixels wPx hPx
             && all rowCovered mRows
      spec = MenuSpec
        { msW          = wPx
        , msH          = hPx
        , msCellW      = cw
        , msCellH      = ch
        , msPpem       = labelPpem ch
        , msBg         = Nothing
        , msCardBg     = cardBg
        , msTextFg     = textFg
        , msAccelFg    = accelFg
        , msSelBg      = selBg
        , msSelFg      = selFg
        , msBorder     = borderCol
        , msSep        = sepCol
        , msShadowA    = shadowA
        , msScrollUp   = top > 0
        , msScrollDown = top + vis < n
        , msRows       = mRows
        }
  if ok then Just ((max 0 y0, max 0 x0, wCells, hCells), spec) else Nothing

rowCovered :: MenuRow -> Bool
rowCovered MenuSep = True
rowCovered (MenuItem l h _) = fineCovers l && fineCovers h

-- | Build a graphical autocomplete popup spec at @z = 2@.
buildCompleteSpec
  :: Editor -> (Int, Int) -> IM.IntMap RGB8 -> Maybe RGB8
  -> Maybe ((Int, Int, Int, Int), CompletePopupSpec)
buildCompleteSpec ed (cw, ch) pal termBg
  | edFocus ed /= FEdit = Nothing
  | otherwise = do
      cp <- edComplete ed
      let (rows, cols) = edSize ed
          (y0, x0, h0, w0) = completeGeom ed cp
          wCells = min (cols - max 0 x0) w0
          hCells = min (rows - max 0 y0) h0
          wPx = wCells * cw
          hPx = hCells * ch
          items = map T.unpack (take hCells (drop (cpTop cp) (cpItems cp)))
          tn   = resolvedTheme ed
          th   = themeFor tn
          res  = termRGB (isDarkTheme tn) pal termBg
          (textFg, cardBg) = resolveThemeStyle th res (thMenuItem th)
          (selFg, selBg)   = resolveThemeStyle th res (thMenuSel th)
          border = blendRGB cardBg textFg 24 100
          ok = wCells >= 2 && hCells >= 1
                 && fitsPixelCap maxChromePixels wPx hPx
                 && all fineCovers items
          spec = CompletePopupSpec
            { cpW        = wPx
            , cpH        = hPx
            , cpCw       = cw
            , cpCh       = ch
            , cpPpem     = labelPpem ch
            , cpCardBg   = cardBg
            , cpTextFg   = textFg
            , cpSelBg    = selBg
            , cpSelFg    = selFg
            , cpBorder   = border
            , cpPrefixN  = T.length (cpPrefix cp)
            , cpSelIdx   = cpSel cp - cpTop cp
            , cpItemsTxt = items
            }
      if ok then Just ((max 0 y0, max 0 x0, wCells, hCells), spec) else Nothing

------------------------------------------------------------------------------
-- Rasterisers

-- | Render any 'ChromeKey' into RGBA bytes, updating 'FineCache' and using
-- the caller's mini-icon lookup for explorer file icons.
renderChromeKey
  :: TextFaceSet -> Maybe FineCache
  -> (IconKind -> Int -> Maybe BS.ByteString)
  -> ChromeKey
  -> (Maybe FineCache, Maybe BS.ByteString)
renderChromeKey faces mfc getIcon key = case key of
  CkPanel s        -> renderModal faces mfc s
  CkMenuBar s      -> renderMenuBarGfx mfc s
  CkStatusBar s    -> renderStatusBarGfx mfc s
  CkHintBar s      -> renderHintBarGfx mfc s
  CkExpHdr s       -> renderExplorerHdrGfx mfc getIcon s
  CkExpRow s       -> renderExplorerRowGfx mfc getIcon s
  CkExpEmpty s     -> (mfc, Just (renderExplorerEmptyGfx s))
  CkExpCollapsed s -> renderExplorerCollapsedGfx mfc s
  CkScrollBar s    -> (mfc, Just (renderScrollBarGfx s))

-- Helper: prepare FineCache (Regular + lazily-initialised Bold) for a list of
-- @(bold, text)@ runs, returning each run's placed glyphs and exact advance width.
withFineStyledRuns
  :: Maybe FineCache -> Int -> [(Bool, String)]
  -> (FineCache -> [(Placed, Double)] -> BS.ByteString)
  -> (Maybe FineCache, Maybe BS.ByteString)
withFineStyledRuns mfc ppem runs paint = case fineFont of
  Nothing -> (mfc, Nothing)
  Just f ->
    let !fc0 = cacheForPpem f ppem mfc
        placeOne (bold, str) =
          let (useRealB, runF) = if bold
                then case fineBoldFont of
                       Just fb -> (True, fb)
                       Nothing -> (False, f)
                else (False, f)
          in (useRealB, placeRunWithWidth runF ppem str)
        tagged = map placeOne runs
        (!missR, !missB) = foldl'
          (\(!accR, !accB) (useRealB, (pl, _)) ->
             if useRealB
               then (accR, collectMissingGids (fcBoldMasks fc0) pl accB)
               else (collectMissingGids (fcMasks fc0) pl accR, accB))
          (IS.empty, IS.empty)
          tagged
        !fc1 = populateMissing f fc0 missR
        !fc2 = case fineBoldFont of
                 Just fb -> populateMissingBold fb fc1 missB
                 Nothing -> fc1
        !bs  = paint fc2 (map snd tagged)
    in (Just fc2, Just bs)

-- Blit a run placed by 'withFineStyledRuns', using real hinted 'fineBoldFont'
-- masks when @bold@ is True (falling back to synthetic bold if absent).
blitStyledRun
  :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> Int
  -> FineCache -> Int -> Double -> Int -> RGB8 -> Bool -> Placed -> IO ()
blitStyledRun dst !w !h !cx0 !cy0 !cx1 !cy1 fc !ppem !x0 !iy !rgb !bold placed
  | bold, isJust fineBoldFont = blitPlaced dst w h cx0 cy0 cx1 cy1 (fcBoldMasks fc) ppem x0 iy rgb False placed
  | otherwise                 = blitPlaced dst w h cx0 cy0 cx1 cy1 (fcMasks fc)     ppem x0 iy rgb bold  placed

renderMenuBarGfx :: Maybe FineCache -> MenuBarSpec -> (Maybe FineCache, Maybe BS.ByteString)
renderMenuBarGfx mfc s = case fineFont of
  Nothing -> (mfc, Nothing)
  Just f ->
    let !w = mbW s; !h = mbH s; !cw = mbCw s; !ppem = mbPpem s
        !baseY = round (rowBaseline f ppem 0 (fromIntegral h)) :: Int
        runs = [ (mbsActive slot, mbsTitle slot) | slot <- mbSlots s ]
    in withFineStyledRuns mfc ppem runs $ \fc placedW ->
         let items = zip (mbSlots s) placedW
         in BI.unsafeCreate (w * h * 4) $ \dst -> do
              fillRGBA dst w h (Just (mbBg s))
              fillRectRGBA dst w h 0 (h - 1) w 1 (mbBorder s)
              forM_ items $ \(slot, (pl, tw)) -> do
                let !slotX = mbsCol slot * cw
                    !slotW = (length (mbsTitle slot) + 2) * cw
                    !fg    = if mbsActive slot then mbActFg s else mbFg s
                    !tx    = fromIntegral slotX + max (fromIntegral cw * 0.5) ((fromIntegral slotW - tw) / 2)
                    slotF  = if mbsActive slot then fromMaybe f fineBoldFont else f
                when (mbsActive slot) $
                  blitRoundedRect dst w h 0 0 w h
                    (fromIntegral slotX + 1) 1 (fromIntegral (max 2 (slotW - 2))) (fromIntegral (max 2 (h - 3)))
                    3 (mbActBg s)
                blitStyledRun dst w h slotX 0 (slotX + slotW) h fc ppem tx baseY fg (mbsActive slot) pl
                when (mbShowMnem s) $ case mbsMnemIdx slot of
                  Just mi | mi >= 0 && mi < length (mbsTitle slot) -> do
                    let !preW = snd (placeRunWithWidth slotF ppem (take mi (mbsTitle slot)))
                        !chW  = snd (placeRunWithWidth slotF ppem (take 1 (drop mi (mbsTitle slot))))
                        !ux   = round (tx + preW) :: Int
                        !uw   = max 2 (round chW :: Int)
                    fillRectRGBA dst w h ux (min (h - 2) (baseY + 2)) uw 1 fg
                  _ -> pure ()

renderStatusBarGfx :: Maybe FineCache -> StatusBarSpec -> (Maybe FineCache, Maybe BS.ByteString)
renderStatusBarGfx mfc s = case fineFont of
  Nothing -> (mfc, Nothing)
  Just f ->
    let !w = sbW s; !h = sbH s; !cw = sbCw s; !ppem = sbPpem s
        !baseY = round (rowBaseline f ppem 0 (fromIntegral h)) :: Int
        runs = [(False, sbLeftText s), (False, sbMsgText s), (False, sbRightTxt s)]
    in withFineStyledRuns mfc ppem runs $ \fc placedW ->
         let ((plL, _), (plM, _), (plR, rw)) = case placedW of
               [a, b, c] -> (a, b, c)
               _         -> ((PNil, 0), (PNil, 0), (PNil, 0))
             !rightX = sbRightCol s * cw
             !msgX   = sbMsgCol s * cw
             !leftX  = 3 * cw
             !leftClip = if null (sbMsgText s) then rightX - cw else min rightX (msgX - cw `div` 2)
         in BI.unsafeCreate (w * h * 4) $ \dst -> do
              fillRGBA dst w h (Just (sbBg s))
              fillRectRGBA dst w h 0 0 w 1 (sbBorder s)
              when (sbModified s) $
                drawFilledCircleRGBA dst w h
                  (fromIntegral cw * 1.5) (fromIntegral h * 0.5)
                  (max 2.5 (fromIntegral h * 0.19)) (sbDotCol s)
              blitStyledRun dst w h leftX 0 (max leftX leftClip) h fc ppem (fromIntegral leftX) baseY (sbFg s) False plL
              when (not (null (sbMsgText s)) && msgX < rightX - cw) $
                blitStyledRun dst w h msgX 0 (rightX - cw `div` 2) h fc ppem (fromIntegral msgX) baseY (sbKeyFg s) False plM
              let !rx = max (fromIntegral rightX) (fromIntegral w - rw - fromIntegral cw * 0.5)
              blitStyledRun dst w h (max 0 (rightX - cw)) 0 w h fc ppem rx baseY (sbFg s) False plR

renderHintBarGfx :: Maybe FineCache -> HintBarSpec -> (Maybe FineCache, Maybe BS.ByteString)
renderHintBarGfx mfc s = case fineFont of
  Nothing -> (mfc, Nothing)
  Just f ->
    let !w = hbW s; !h = hbH s; !cw = hbCw s; !ppem = hbPpem s
        !baseY = round (rowBaseline f ppem 0 (fromIntegral h)) :: Int
        runs = concatMap (\it -> [(True, hiKey it), (False, hiLabel it)]) (hbItems s)
    in withFineStyledRuns mfc ppem runs $ \fc placedW ->
         let pairs [] = []
             pairs (a : b : rest) = (a, b) : pairs rest
             pairs _ = []
             entries = zip (hbItems s) (pairs placedW)
         in BI.unsafeCreate (w * h * 4) $ \dst -> do
              fillRGBA dst w h (Just (hbBg s))
              forM_ entries $ \(it, ((plK, kwText), (plL, _))) -> do
                let !kx = hiCol it * cw
                    !kwCells = strCells (hiKey it)
                    !kwPx = max cw (kwCells * cw)
                    !ktx = fromIntegral kx + max 1 ((fromIntegral kwPx - kwText) / 2)
                    !lx = (hiCol it + kwCells + 1) * cw
                when (kx < w) $ do
                  blitRoundedRect dst w h 0 0 w h
                    (fromIntegral kx) 1 (fromIntegral kwPx) (fromIntegral (max 2 (h - 2)))
                    3 (hbKeyBg s)
                  blitStyledRun dst w h kx 0 (min w (kx + kwPx)) h fc ppem ktx baseY (hbKeyFg s) True plK
                  blitStyledRun dst w h lx 0 w h fc ppem (fromIntegral lx) baseY (hbFg s) False plL

renderExplorerHdrGfx
  :: Maybe FineCache -> (IconKind -> Int -> Maybe BS.ByteString) -> ExplorerHdrSpec
  -> (Maybe FineCache, Maybe BS.ByteString)
renderExplorerHdrGfx mfc getIcon s = case fineFont of
  Nothing -> (mfc, Nothing)
  Just f ->
    let !w = ehW s; !h = ehH s; !cw = ehCw s; !ppem = ehPpem s
        !baseY = round (rowBaseline f ppem 0 (fromIntegral h)) :: Int
        runs = [(True, ehTitle s), (True, "\xab"), (True, "\x2715")]
    in withFineStyledRuns mfc ppem runs $ \fc placedW ->
         let (plTitle, plColl, plClose) = case placedW of
               [(a, _), (b, _), (c, _)] -> (a, b, c)
               _                        -> (PNil, PNil, PNil)
             !iconSz = max 8 (h - 4)
             !tx0 = 4 + iconSz + 4
             !collX = ehCollCol s * cw
             !closeX = ehCloseCol s * cw
         in BI.unsafeCreate (w * h * 4) $ \dst -> do
              fillRGBA dst w h (Just (ehBg s))
              case getIcon IkFolder iconSz of
                Just rgba -> blitRgbaClipped dst w h 4 ((h - iconSz) `div` 2) iconSz iconSz rgba
                Nothing   -> pure ()
              blitStyledRun dst w h tx0 0 (max tx0 (collX - 2)) h fc ppem (fromIntegral tx0) baseY (ehFg s) True plTitle
              blitStyledRun dst w h collX 0 (min w (collX + cw)) h fc ppem (fromIntegral collX) baseY (ehFg s) True plColl
              blitStyledRun dst w h closeX 0 (min w (closeX + cw)) h fc ppem (fromIntegral closeX) baseY (ehFg s) True plClose
              fillRectRGBA dst w h (w - 1) 0 1 h (ehDivCol s)

renderExplorerRowGfx
  :: Maybe FineCache -> (IconKind -> Int -> Maybe BS.ByteString) -> ExplorerRowSpec
  -> (Maybe FineCache, Maybe BS.ByteString)
renderExplorerRowGfx mfc getIcon s = case fineFont of
  Nothing -> (mfc, Nothing)
  Just f ->
    let !w = erW s; !h = erH s; !cw = erCw s; !ppem = erPpem s
        !baseY = round (rowBaseline f ppem 0 (fromIntegral h)) :: Int
        runs = [(erBold s, erName s), (False, erSize s)]
    in withFineStyledRuns mfc ppem runs $ \fc placedW ->
         let ((plName, _), (plSize, sizeRunW)) = case placedW of
               [a, b] -> (a, b)
               _      -> ((PNil, 0), (PNil, 0))
             !iconSz = max 8 (h - 4)
             !indPx  = 4 + erIndent s * max 8 (cw + cw `div` 2)
             !triW   = max 6 (cw - 2)
             !iconX  = indPx + triW + 2
             !nameX  = iconX + iconSz + 4
             !badgeSpace = if erBadge s /= 0 then cw + 2 else 4
             !sizeW  = if null (erSize s) then 0 else ceiling sizeRunW + 6
             !nameClip = max nameX (w - 2 - badgeSpace - sizeW)
         in BI.unsafeCreate (w * h * 4) $ \dst -> do
              fillRGBA dst w h (Just (erBg s))
              case erSelPill s of
                Just pil ->
                  blitRoundedRect dst w h 0 0 (w - 1) h
                    2 1 (fromIntegral (max 2 (w - 5))) (fromIntegral (max 2 (h - 2)))
                    3 pil
                Nothing -> pure ()
              -- Disclosure triangle for directories.
              when (erIsDir s) $
                drawTriangle dst w h (indPx + triW `div` 2) (h `div` 2) (max 3 (h `div` 5)) (erExpanded s) (erFg s)
              -- Mini vector file-type icon.
              case getIcon (erIcon s) iconSz of
                Just rgba -> blitRgbaClipped dst w h iconX ((h - iconSz) `div` 2) iconSz iconSz rgba
                Nothing   -> pure ()
              blitStyledRun dst w h nameX 0 nameClip h fc ppem (fromIntegral nameX) baseY (erFg s) (erBold s) plName
              when (not (null (erSize s))) $ do
                let !sx = max nameClip (w - 2 - badgeSpace - sizeW + 4)
                blitStyledRun dst w h sx 0 (w - 2 - badgeSpace) h fc ppem (fromIntegral sx) baseY (erSizeFg s) False plSize
              when (erBadge s == 1) $
                drawFilledCircleRGBA dst w h
                  (fromIntegral (w - 2 - cw `div` 2)) (fromIntegral h * 0.5)
                  (max 2.2 (fromIntegral h * 0.16)) (erBadgeCol s)
              when (erBadge s == 2) $
                drawDiamond dst w h (w - 2 - cw `div` 2) (h `div` 2) (max 2 (h `div` 5)) (erBadgeCol s)
              fillRectRGBA dst w h (w - 1) 0 1 h (erDivCol s)

renderExplorerEmptyGfx :: ExplorerEmptySpec -> BS.ByteString
renderExplorerEmptyGfx s =
  let !w = eeW s; !h = eeH s
  in BI.unsafeCreate (w * h * 4) $ \dst -> do
       fillRGBA dst w h (Just (eeBg s))
       fillRectRGBA dst w h (w - 1) 0 1 h (eeDivCol s)

renderExplorerCollapsedGfx :: Maybe FineCache -> ExplorerCollapsedSpec -> (Maybe FineCache, Maybe BS.ByteString)
renderExplorerCollapsedGfx mfc s = case fineFont of
  Nothing -> (mfc, Nothing)
  Just f ->
    let !w = ecW s; !h = ecH s; !ch = ecCh s; !ppem = ecPpem s
        !baseY = round (rowBaseline f ppem 0 (fromIntegral ch)) :: Int
    in withFineStyledRuns mfc ppem [(True, "\xbb")] $ \fc placedW ->
         let (plChv, tw) = case placedW of { [a] -> a; _ -> (PNil, 0) }
             !tx = max 1 ((fromIntegral (w - 1) - tw) / 2)
         in BI.unsafeCreate (w * h * 4) $ \dst -> do
              fillRGBA dst w h (Just (ecBg s))
              blitStyledRun dst w h 0 0 (w - 1) ch fc ppem tx baseY (ecFg s) True plChv
              fillRectRGBA dst w h (w - 1) 0 1 h (ecDivCol s)

renderScrollBarGfx :: ScrollBarSpec -> BS.ByteString
renderScrollBarGfx s =
  let !w = scW s; !h = scH s
  in BI.unsafeCreate (w * h * 4) $ \dst -> do
       fillRGBA dst w h (Just (scTrackBg s))
       if scVertical s
         then let !pad = max 1 (w `div` 5)
                  !tw  = max 3 (w - 2 * pad)
                  !rad = max 1 (tw `div` 2)
              in drawRoundedRectRGBA dst w h pad (scThumbStart s) tw (scThumbLen s) rad (scThumbCol s) 255
         else let !pad = max 1 (h `div` 4)
                  !th  = max 3 (h - 2 * pad)
                  !rad = max 1 (th `div` 2)
              in drawRoundedRectRGBA dst w h (scThumbStart s) pad (scThumbLen s) th rad (scThumbCol s) 255

-- The same card description feeds the native surface and Kitty. Its key
-- contains only visible content, never the editor, browser or screen.
data CardPart
  = CardText !Int !Int !Int !Bool !Bool !RGB8 !T.Text
  | CardBox !Int !Int !Int !RGB8
  | CardIcon !Int !Int !IconKind
  | CardField !Int !Int !RowStripKey
  | CardBase !RGB8
  | CardRule !RGB8
  | CardPill !Int !Int !Int !RGB8
  | CardDot !Int !Int !Char !RGB8
  | CardMarks !Int ![Int]
  | CardFonts !(Int,Int,Int,Int,[Int])
  | CardBadge !Char !RGB8
  | CardSpinner !Int !Int !Int !RGB8
  | CardSwitch !Int !Int !Bool !RGB8
  | CardCheck !Int !Bool !RGB8
  | CardArrow !Int !Int !Bool !RGB8
  deriving (Eq,Ord)

data ModalSpec = ModalSpec !Int !Int !Int !Int !RGB8 !RGB8 ![CardPart]
  deriving (Eq,Ord)

instance Show ModalSpec where
  show (ModalSpec w h _ _ _ _ _) = "Modal " ++ show (w,h)

type Modal = ((Int,Int,Int,Int),ModalSpec)

-- Search and path completions share the chrome row cache. Reuse the laid-out
-- screen for horizontally scrolled fields, match spans and wide characters.
buildPanelSpecs :: TextFaceSet -> Editor -> Screen -> (Int,Int) -> IM.IntMap RGB8 -> Maybe RGB8
                -> [((Int,Int,Int,Int),ChromeKey)]
buildPanelSpecs faces ed scr (cw,ch) pal termBg
  | edSearchMode ed, edFocus ed == FMenu || isJust (edCtxMenu ed) =
      let back = ed { edFocus = FSearch, edCtxMenu = Nothing }
      in buildPanelSpecs faces back ((renderEditor back) { scrCursor = Nothing }) (cw,ch) pal termBg
  | edSearchMode ed, Just ss <- edSearch ed =
      let (top,left,h,w) = searchRegion (computeLayout ed)
          headers = S.headerLines ss
          mk r header =
            let line = top+r
                at = slice line left w
                mono c n =
                  let cur = case scrCursor scr of
                        Just (y,x) | y == line && x >= left+c && x < left+c+n ->
                          Just (StripCursor (x-left-c) fg True)
                        _ -> Nothing
                  in [CardField 0 c key | Just key <- [buildSurfaceRowStripKey faces
                        (textMetrics (tfsReg faces) cw ch) res (scrCells scr) (scrW scr) line (left+c) n cur]]
                control (c,t,ctl) =
                  let on = case ctl of
                        CtlCase -> S.ssCase ss
                        CtlWord -> S.ssWord ss
                        CtlRegex -> S.ssRegex ss
                        CtlDocs -> S.ssDocs ss
                        CtlReplToggle -> S.ssShowReplace ss
                        CtlReplaceAll -> S.focusedReplaceAll ss
                      txt = T.pack (init (tail t))
                  in [CardPill 0 c (length t) (if on then accent else soft),
                      CardText 0 c (length t) True True (if on then sel else fg) txt]
                field f name =
                  let (n,buttons) = fieldValueWidth ss 0 w f
                      c = searchFieldValueCol
                  in if c+n > w || any (\(col,txt,_) -> col < c+n || col+length txt > w) buttons
                     then mono 0 w
                     else CardText 0 1 (c-1) True False fg name : mono c n ++ concatMap control buttons
                parts = case header of
                  Just S.HLScope -> [CardBase soft,CardText 0 3 (w-3) True False fg (T.stripEnd (T.drop 3 at))]
                     ++ [if S.ssRunning ss then CardSpinner 0 1 (S.ssSpin ss `mod` 8) fg
                         else CardText 0 1 2 True True fg "⌕"]
                  Just S.HLFind -> field S.SFFind "Find"
                  Just S.HLReplace -> field S.SFReplace "Replace"
                  Just S.HLInclude -> field S.SFInclude "Files"
                  Just S.HLExclude -> field S.SFExclude "Exclude"
                  Just S.HLSummary -> [CardText 0 1 (w-1) False False fg (T.strip at)]
                  Just S.HLDivider -> [CardRule soft]
                  Nothing | T.null (T.strip at) -> []
                          | let marker = scrCells scr A.! (line*scrW scr+left+1)
                          , cellChar marker `elem` ['▸','▾'] ->
                              let colour = res False (styleBg (cellStyle marker))
                              in [CardBase colour,CardArrow 0 1 (cellChar marker == '▾')
                                    (res True (styleFg (cellStyle marker)))] ++ mono 3 (w-3)
                          | otherwise -> mono 0 w
            in panel line left w bg parts
      in [mk r hdr | (r,hdr) <- zip [0..h-1] (map Just headers ++ repeat Nothing)
                   , valid (top+r) left w]
  | Just dv <- edDirView ed, Just pf <- dvPathField dv, not (null (pfCands pf))
  , edFocus ed == FEdit, isNothing (edCtxMenu ed) =
      let (y,x,w,h) = pathCandGeom ed dv pf
          item i (_,dir) =
            let on = pfCandTop pf+i == pfCandSel pf
                name = T.stripEnd (slice (y+i) (x+1) (w-1))
                ink = if on then sel else fg
            in panel (y+i) x w (if on then accent else soft)
               ([CardArrow 0 0 False ink | dir] ++ [CardText 0 1 (w-1) dir False ink name])
      in [item i entry | (i,entry) <- zip [0..h-1] (drop (pfCandTop pf) (pfCands pf)), valid (y+i) x w]
  | otherwise = []
  where
    tn = resolvedTheme ed
    res = termRGB (isDarkTheme tn) pal termBg
    th = themeFor tn
    (fg,bg) = resolveThemeStyle th res (thText th)
    (sel,accent) = resolveThemeStyle th res (thButtonFocus th)
    soft = blendRGB bg fg 14 100
    valid r c n = r >= 0 && r < scrH scr && c >= 0 && n >= 4 && c+n <= scrW scr
               && fitsPixelCap maxChromePixels (n*cw) ch
    slice r c n = T.pack [a | i <- [c..c+n-1], let a = cellChar (scrCells scr A.! (r*scrW scr+i)), a /= '\0']
    panel r c n colour parts = ((r,c,n,1),CkPanel (ModalSpec (n*cw) ch cw ch colour colour
                                 (CardBase colour:CardFonts (textFaceIds faces):parts)))

-- Only the rendering copy loses modal focus. The real editor continues to
-- own input, focus restoration, scrolling and the terminal mouse protocol.
modalFrame :: Maybe TextFaceSet -> Editor -> Screen -> (Editor, Screen, Maybe Modal)
modalFrame fonts ed scr = case fonts >>= modalSpec ed scr of
  Just modal ->
    let back = ed { edFocus = if edSearchMode ed then FSearch else FEdit, edDialog = Nothing, edBrowser = Nothing
                  , edQuickOpen = Nothing, edDefPick = Nothing, edComplete = Nothing
                  , edCtxMenu = Nothing, edLoading = Nothing }
    in if chromeOverlayActive back
         then (back,(renderEditor back) { scrCursor = Nothing, scrHint = Nothing },Just modal)
         else (ed,scr,Nothing)
  Nothing -> (ed,scr,Nothing)

modalSpec :: Editor -> Screen -> TextFaceSet -> Maybe Modal
modalSpec ed scr faces = do
  guard (cfgTextRender (edConfig ed) && edGfxKitty ed)
  (cw,ch) <- edCellPx ed
  case edLoading ed of
    Just (name,tick) -> do
      let w = min (scrW scr-2) (max 24 (strCells (takeCells (scrW scr) name)+15))
          h = 3
          theme = themeFor (resolvedTheme ed)
          res = termRGB (isDarkTheme (resolvedTheme ed)) IM.empty Nothing
          (fg,bg) = resolveThemeStyle theme res (thDialog theme)
          border = blendRGB bg fg 30 100
          parts = [CardFonts (textFaceIds faces),CardSpinner 1 1 (tick `mod` 8) fg,CardText 1 4 (w-5) True False fg
                    ("Loading " <> T.pack (takeCells (w-14) name) <> "…")]
      guard (cw >= 4 && ch >= 8 && w >= 16 && scrH scr >= h && fitsPixelCap maxMenuPixels (w*cw) (h*ch))
      pure (((scrH scr-h) `div` 2,(scrW scr-w) `div` 2,w,h), ModalSpec (w*cw) (h*ch) cw ch bg border parts)
    Nothing -> dialogSpec faces ed scr cw ch

dialogSpec :: TextFaceSet -> Editor -> Screen -> Int -> Int -> Maybe Modal
dialogSpec faces ed scr cw ch = do
  let lo = computeLayout ed
  (y,x,h,w) <- case edFocus ed of
    FDialog -> (\d -> dialogGeom ed d lo) <$> edDialog ed
    FBrowser -> Just (browserBox ed)
    FQuickOpen | isJust (edQuickOpen ed) -> Just (quickOpenGeom ed)
    FDefPick | isJust (edDefPick ed) -> Just (defPickGeom ed)
    _ -> Nothing
  guard (isNothing (edLoading ed) && isNothing (edCtxMenu ed)
         && cw >= 4 && ch >= 8 && w >= 6 && h >= 3 && x >= 0 && y >= 0
         && x+w <= scrW scr && y+h <= scrH scr
         && fitsPixelCap maxMenuPixels (w*cw) (h*ch))
  let tn = resolvedTheme ed
      th = themeFor tn
      res = termRGB (isDarkTheme tn) IM.empty Nothing
      (fg,bg) = resolveThemeStyle th res (thDialog th)
      (sel,accent) = resolveThemeStyle th res (thButtonFocus th)
      border = blendRGB bg fg 28 100
      muted = blendRGB fg bg 26 100
      soft = blendRGB bg fg 12 100
      cell r c = scrCells scr A.! ((y+r)*scrW scr+x+c)
      slice r c n = T.pack [a | i <- [c..min (w-2) (c+n-1)], let a = cellChar (cell r i), a /= '\0']
      label r c n bold centered col t =
        CardText r c (min n (w-1-c)) bold centered col (T.copy (T.strip t))
      title = case edDialog ed of
        Just d -> dlgTitle d
        _ -> T.dropAround (\c -> c == '─' || c == ' ' || c == '═') (slice 0 1 (w-2))
      badge = case edDialog ed of
        Just d | title == "Error" || dlgKind d == DKFileOpReport -> [CardBadge 'x' (197,48,51)]
               | dlgKind d `elem` [DKConfirmDelete,DKFileClash,DKConfirmOverwrite,DKConfirmRevert,
                     DKConfirmImageSave,DKConfirmQuitFileOp,DKXferQuit,DKConfirmReplaceAll,
                     DKConfirmQuit,DKConfirmQuitAll,DKConfirmClose,DKConfirmKillTerm] ->
                   [CardBadge '!' (171,84,0)]
               | dlgKind d `elem` [DKMessage,DKXferDrop,DKRecover,DKSessionChanged,DKConfirmSaveAll,
                     DKConfirmCloseFolder,DKXferDownload,DKXferUpload,DKConfirmCloseTerm,DKConfirmQuitTerm] ->
                   [CardBadge 'i' (30,77,143)]
        _ -> []
      header = [CardBox 0 0 w accent,label 0 3 (w-6) True True sel title] ++ badge
      footer = [label (h-2) 2 (w-4) False False muted (slice (h-2) 2 (w-4))]
      help = [(rr+1,cc+2,t,heading,key) | (rr,cc,t,heading,key) <- helpRuns (w-4)]
      art = M.fromList (aboutFrameCells (w-4) (edAboutTick ed))
      mono r c n = do
        let cursor = case scrCursor scr of
              Just (cr,cc) | cr == y+r && cc >= x+c && cc < x+c+n ->
                Just (StripCursor (cc-x-c) (res True (styleFg (cellStyle (cell r (cc-x))))) True)
              _ -> Nothing
        k <- buildSurfaceRowStripKey faces (textMetrics (tfsReg faces) cw ch) res
               (scrCells scr) (scrW scr) (y+r) (x+c) n cursor
        pure [CardField r c k]
      selected r on = [CardBox r 1 (w-2) accent | on]
      dialogRow d scroll (r,dr) = case dr of
        DRMsg t | dlgKind d == DKAbout ->
          if r+scroll <= aboutCanvasH
            then pure [CardDot r (c+2) a (res True (styleFg sty))
                      | ((rr,c),Cell a sty) <- M.toList art, rr == r+scroll-1, a /= ' ']
            else pure [label r 2 (w-4) ("version" `T.isPrefixOf` T.strip t) True fg t]
        DRMsg t | dlgKind d == DKHelp ->
          if r+scroll <= helpCanvasH
            then pure (concat
                 [ [CardPill r c n soft | key || heading] ++
                   [label r c n (heading || key) key fg txt]
                 | (rr,c,txt,heading,key) <- help, rr == r+scroll,
                   let n = min (w-c-1) (textCells txt+1), n > 0 ])
            else pure [label r 2 (w-4) False True muted t]
        DRButtons buttons ->
          let total = sum [T.length b+4 | (_,b) <- buttons] + length buttons-1
              start = 2 + max 0 ((w-4-total) `div` 2)
              button c (i,b) =
                let n = T.length b+4
                    on = focusedButton d == Just i
                in (c+n+1,[CardBox r c n (if on then accent else soft),
                            label r c n True True (if on then sel else fg) b])
          in pure (concat (snd (mapAccumL button start buttons)))
        DRField i li _ -> do
          let name = fLabel (dlgFields d !! i)
              c = 3 + textCells name
          guard (c < w-2)
          field <- mono r c (w-2-c)
          pure ([label r 2 (c-2) False False fg name | li == 0] ++ field)
        DROption i ->
          let (t,on) = dlgOptions d !! i
              focus = dlgFocus d == length (dlgFields d)+i
              ink = if focus then sel else fg
          in pure (selected r focus ++ [CardCheck r on ink,label r 6 (w-8) False False ink t])
        DRChoice i ->
          let choice = dlgChoices d !! i
              (open,_,close) = choiceControlCols w d choice
              focus = dlgFocus d == length (dlgFields d)+length (dlgOptions d)+i
              ink = if focus then sel else fg
              value = case drop (chIx choice) (chValues choice) of
                v:_ -> v
                [] -> ""
              control | chValues choice == ["off","on"] =
                          [CardSwitch r (close-1) (chIx choice == 1)
                            (if focus then sel else if chIx choice == 1 then accent else muted)]
                      | otherwise =
                          [ CardPill r (open+3) (close-open-1) (if focus then blendRGB accent sel 18 100 else soft)
                          , label r (open+2) 1 True True ink "‹"
                          , label r (open+3) (close-open-1) True True ink value
                          , label r (close+2) 1 True True ink "›" ]
          in pure (selected r focus ++ [label r 4 (open-2) False False ink (chLabel choice)] ++ control)
        DRBlank -> pure []
        DRHeader t -> pure [CardPill r 1 (w-2) soft,label r 2 (w-4) True False fg t]
        DRNote _ -> pure [label r 4 (w-6) False False muted (slice r 2 (w-4))]
        DRMsg _ -> pure [label r 2 (w-4) False False fg (slice r 2 (w-4))]
      browser br =
        let entries = take (h-4) (drop (brTop br) (Br.visibleRows br))
            item (r,(depth,node)) =
              let c = 2+depth*2
                  on = brSelected br == brTop br+r-2
                  icon = if fnParent node then IkFolderUp else iconKindFor (fnPath node) (fnIsDir node)
              in selected r on ++
                 [CardArrow r (c-1) (fnExpanded node) (if on then sel else muted)
                   | fnIsDir node, not (fnParent node), c+2 < w-1] ++
                 [CardIcon r c icon | c+2 < w-1] ++
                 [label r (c+2) (w-4-c) (fnIsDir node) False (if on then sel else fg)
                    (slice r (c+2) (w-4-c)) | c+2 < w-2]
        in [label 1 2 (w-4) True False fg (slice 1 2 (w-4))]
           ++ concatMap item (zip [2..] entries)
           ++ [label (h-2) 2 (w-4) False False muted (slice (h-2) 2 (w-4))]
  parts <- case (edFocus ed,edDialog ed,edBrowser ed) of
    (FBrowser,_,Just br) -> pure (browser br)
    (FQuickOpen,_,_) -> do
      q <- edQuickOpen ed
      field <- mono 1 4 (w-6)
      let item (r,(_,path,ps)) =
            let on = Q.qoSel q == Q.qoTop q+r-2
                txt = T.copy (T.take (w-5) path)
                prefix | Q.qoCommandMode q = label r 2 2 True True muted "›"
                       | otherwise = CardIcon r 2 (iconKindFor (T.unpack txt) False)
            in selected r on ++ [prefix,label r 4 (w-5) False False (if on then sel else fg) txt,
                                 CardMarks r (takeWhile (<w-5) ps)]
          items = take (h-4) (drop (Q.qoTop q) (Q.qoMatches q))
      pure ([CardPill 1 1 (w-2) soft,label 1 2 2 True True fg "›"] ++ field ++
            (if null items then [label 2 2 (w-4) False False muted (slice 2 2 (w-4))]
             else concatMap item (zip [2..] items)) ++ footer)
    (FDefPick,_,_) -> do
      dp <- edDefPick ed
      let pw = min 44 (max 16 ((w-2)*2 `div` 5))
          item (r,it) =
            let on = Def.dpSel dp == Def.dpTop dp+r-1
                c = pw+5
            in selected r on ++ [CardIcon r 1 (iconKindFor (Def.diPath it) False),
                label r 3 pw True False (if on then sel else fg) (slice r 2 pw)] ++
                [label r c (w-c-1) False False (if on then sel else muted) (slice r c (w-c-1)) | c < w-1]
          items = take (h-3) (drop (Def.dpTop dp) (Def.dpItems dp))
      pure ((if null items then [label 1 2 (w-4) False False muted (slice 1 2 (w-4))]
             else concatMap item (zip [1..] items)) ++ footer)
    (FDialog,Just d,_) ->
      let rs = dialogRows d
          scroll = dialogScroll (h-2) d
          visible = take (h-2) (drop scroll rs)
      in do
        let dropdown = do
              ix <- edChoiceDrop ed
              box <- choiceDropdown ed d ix
              pure (ix,box)
            item rd@(r,_) = case dropdown of
              Just (ix,(dy,_,n,_,start)) |
                        let off = y+r-dy, off >= 0 && off < n,
                        Just ci <- focusedChoice d ->
                let choice = dlgChoices d !! ci
                    i = start+off
                    on = i == ix
                    ink = if on then sel else fg
                    value = chValues choice !! i
                in pure $ [CardBox r 1 (w-2) (if on then accent else soft),
                         label r 2 3 True True ink (if chIx choice == i then "•" else ""),
                         label r 5 (w-7) on False ink value] ++
                         [label r (w-3) 2 True True ink "▲" | off == 0 && start > 0] ++
                         [label r (w-3) 2 True True ink "▼" | off == n-1 && i+1 < length (chValues choice)]
              _ -> dialogRow d scroll rd
        body <- concat <$> mapM item (zip [1..] visible)
        pure (body ++ [label 1 (w-2) 1 True True muted "▲" | scroll > 0]
                   ++ [label (h-1) (w-2) 1 True True muted "▼" | scroll+h-2 < length rs])
    _ -> Nothing
  let allParts = CardFonts (textFaceIds faces) : header ++ parts
      valid (CardText _ c n _ _ _ _) = n >= 0 && c >= 0 && c+n <= w
      valid (CardBox _ c n _) = c >= 0 && c+n <= w
      valid _ = True
  guard (all valid allParts)
  pure ((y,x,w,h), ModalSpec (w*cw) (h*ch) cw ch bg border allParts)

renderModal :: TextFaceSet -> Maybe FineCache -> ModalSpec -> (Maybe FineCache,Maybe BS.ByteString)
renderModal faces cache (ModalSpec w h cw ch bg border parts) = case fineFont of
  Just face ->
    let ppem = labelPpem ch
        -- Shape supported text in Fine. For a missing glyph reserve a space,
        -- then adjust subsequent positions by the fallback face's advance.
        labels = [(b,T.unpack t) | CardText _ _ _ b _ _ t <- parts]
        missing = IS.fromList [fromEnum a | (_,txt) <- labels, a <- txt, not (fineCovers [a])]
        chain = (tfsRegKey faces,tfsReg faces) : take maxFallbackFaces (tfsFallbacks faces)
        fallback = IM.unions (map masks chain)
        masks (fk,f) =
          let gids = IM.fromList [(i,g) | i <- IS.toList missing, Just g <- [glyphForChar f (toEnum i)], g > 0]
              sc = populateSingleMissing f (singleCacheFor fk f ppem Nothing) (IS.fromList (IM.elems gids))
          in IM.mapMaybe (\g -> (glyphAdvance f g * fromIntegral ppem / fontUnitsPerEm f,) <$> IM.lookup g (smcMasks sc)) gids
        safe a | IS.notMember (fromEnum a) missing = a
               | IM.member (fromEnum a) fallback = ' '
               | otherwise = '?'
        texts = [(b,map safe txt) | (b,txt) <- labels]
        adjust txt (run,width)
          | IS.null missing = (run,width,[])
          | otherwise = shift 0 txt run
          where
            shift delta (a:as) (PCons gid u rest) =
              let v = case rest of PNil -> width; PCons _ next _ -> next
                  ix = fromEnum a
                  extra = IM.lookup ix fallback
                  delta' = maybe delta (\(advance,_) -> delta + advance - (v-u)) extra
                  (tailRun,end,others) = shift delta' as rest
                  draws = case extra of Just (_,mask) -> (u+delta,mask):others; _ -> others
              in (PCons gid (u+delta) tailRun,end,draws)
            shift delta _ _ = (PNil,width+delta,[])
        marks = IM.fromList [(r,IS.fromList ps) | CardMarks r ps <- parts]
        sz = min (ch-2) (2*cw-1)
        icons = M.fromList [(ik,imageRGBA <$> iconImage ik sz sz) | ik <- nub [k | CardIcon _ _ k <- parts]]
        drawFields _ _ [] = pure ()
        drawFields dst fc ((r,c,k):rest) = do
          let (!fc',!rgba) = renderRowStrip faces (textMetrics (tfsReg faces) cw ch) fc k
          blitRgbaClipped dst w h (c*cw) (r*ch) (rskCols k*cw) ch rgba
          drawFields dst fc' rest
    in withFineStyledRuns cache ppem texts $ \fc runs -> BI.unsafeCreate (4*w*h) $ \dst -> do
      fillRGBA dst w h Nothing
      drawRoundedRectRGBA dst w h 0 0 w h 8 border 255
      drawRoundedRectRGBA dst w h 1 1 (w-2) (h-2) 7 bg 255
      forM_ parts $ \part -> case part of
        CardBase colour -> fillRectRGBA dst w h 0 0 w h colour
        CardRule colour -> fillRectRGBA dst w h 0 (h `div` 2) w 1 colour
        CardPill r c n colour ->
          drawRoundedRectRGBA dst w h (c*cw) (r*ch+1) (n*cw) (ch-2) 4 colour 255
        CardDot r c a colour ->
          let dy = if a == '▄' then ch `div` 2 else 0
              dh = if a == '█' then ch else ch `div` 2
          in drawRoundedRectRGBA dst w h (c*cw) (r*ch+dy) cw dh 2 colour 255
        CardBadge symbol colour -> do
          let cx = 2*cw; cy = ch `div` 2; radius = min cw (cy-1)
              dot u v = drawFilledCircleRGBA dst w h (fromIntegral u) (fromIntegral v) 1 (255,255,255)
              d = max 1 (radius `div` 2)
          drawFilledCircleRGBA dst w h (fromIntegral cx) (fromIntegral cy) (fromIntegral radius) colour
          if symbol == 'x' then forM_ [-d..d] $ \i -> dot (cx+i) (cy+i) >> dot (cx-i) (cy+i)
          else do
            let sign = if symbol == '!' then 1 else -1
            forM_ [-d..d-3] $ \i -> dot cx (cy+sign*i)
            dot cx (cy+sign*d)
        CardSpinner r c tick colour -> forM_ [0..7::Int] $ \i -> do
          let angle = fromIntegral (i+tick) * pi/4
              radius = min (fromIntegral cw * 0.73) (fromIntegral ch * 0.34)
          drawFilledCircleRGBA dst w h (fromIntegral ((c+1)*cw)+radius*cos angle)
            (fromIntegral (r*ch)+fromIntegral ch/2+radius*sin angle) (max 1 (radius/4))
            (blendRGB bg colour (20+10*i) 100)
        CardSwitch r c on ink -> do
          let height = min (ch-4) (2*cw)
              width = 4*cw
              x = c*cw; y = r*ch+(ch-height) `div` 2
          drawRoundedRectRGBA dst w h x y width height (height `div` 2) ink 255
          drawFilledCircleRGBA dst w h (fromIntegral (x + if on then width-height `div` 2 else height `div` 2))
            (fromIntegral (y+height `div` 2)) (max 1 (fromIntegral height/2-2)) bg
        CardBox 0 _ _ colour -> do
          drawRoundedRectRGBA dst w h 1 1 (w-2) (ch+2) 7 colour 255
          fillRectRGBA dst w h 1 (ch `div` 2) (w-2) (ch - ch `div` 2) colour
        CardBox r c n colour ->
          drawRoundedRectRGBA dst w h (c*cw) (r*ch+1) (n*cw) (ch-2) 4 colour 255
        CardCheck r on ink -> do
          let side = max 6 (min (ch-6) (2*cw))
              x = 3*cw; y = r*ch + (ch-side) `div` 2
          drawRoundedRectRGBA dst w h x y side side 3 ink 255
          drawRoundedRectRGBA dst w h (x+2) (y+2) (side-4) (side-4) 2 (if on then ink else bg) 255
        CardArrow r c down ink ->
          drawTriangle dst w h (c*cw+cw `div` 2) (r*ch+ch `div` 2) (max 2 (cw `div` 3)) down ink
        CardIcon r c ik | Just (Just bytes) <- M.lookup ik icons ->
          blitRgbaClipped dst w h (c*cw) (r*ch+(ch-sz) `div` 2) sz sz bytes
        _ -> pure ()
      drawFields dst emptyTextFaceCache [(r,c,k) | CardField r c k <- parts]
      forM_ (zip [(r,c,n,b,center,col) | CardText r c n b center col _ <- parts] (zipWith (adjust . snd) labels runs)) $
        \((r,c,n,b,center,col),(placed,adv,extras)) -> do
          let x0 = c*cw; y0 = r*ch
              x = fromIntegral x0 + if center then max 0 ((fromIntegral (n*cw)-adv)/2) else 0
              base = round (rowBaseline face ppem (fromIntegral y0) (fromIntegral ch))
          blitStyledRun dst w h x0 y0 (x0+n*cw) (y0+ch) fc ppem x base col b placed
          forM_ extras $ \(u,mask) ->
            blitGlyphMaskClipped dst w h x0 y0 (x0+n*cw) (y0+ch) mask (round (x+u)) base col
          forM_ (IM.lookup r marks) $ \indices -> do
            let underline _ PNil = pure ()
                underline i (PCons _ u rest) = do
                  let v = case rest of PNil -> adv; PCons _ next _ -> next
                      a = round (x+u); z = min (x0+n*cw) (round (x+v))
                  when (IS.member i indices && z > a) $
                    fillRectRGBA dst w h a (y0+ch-3) (z-a) 1 col
                  underline (i+1) rest
            underline 0 placed
  _ -> (cache,Nothing)

-- | Render a sleek rounded autocomplete popup card at @z = 2@ with bold
-- matched prefix and rounded selection pill.
renderCompletePopup :: Maybe FineCache -> CompletePopupSpec -> (Maybe FineCache, Maybe BS.ByteString)
renderCompletePopup mfc s = case fineFont of
  Nothing -> (mfc, Nothing)
  Just f ->
    let !w = cpW s; !h = cpH s; !ch = cpCh s; !ppem = cpPpem s
        !pn = cpPrefixN s
        splits = [ splitAt pn it | it <- cpItemsTxt s ]
        runs = concatMap (\(a, b) -> [(True, a), (False, b)]) splits
    in withFineStyledRuns mfc ppem runs $ \fc placedW ->
         let pairs [] = []
             pairs (a : b : rest) = (a, b) : pairs rest
             pairs _ = []
             rows = zip [0 :: Int ..] (pairs placedW)
         in BI.unsafeCreate (w * h * 4) $ \dst -> do
              fillRGBA dst w h Nothing
              -- Rounded opaque card + crisp 1 px border.
              drawRoundedRectRGBA dst w h 0 0 w h 5 (cpBorder s) 255
              drawRoundedRectRGBA dst w h 1 1 (max 1 (w - 2)) (max 1 (h - 2)) 4 (cpCardBg s) 255
              forM_ rows $ \(i, ((plPre, preW), (plRest, _))) -> do
                let !ry = i * ch
                    !isSel = i == cpSelIdx s
                    !fg = if isSel then cpSelFg s else cpTextFg s
                    !baseY = round (rowBaseline f ppem (fromIntegral ry) (fromIntegral ch)) :: Int
                    !tx = fromIntegral (max 4 (cpCw s `div` 2)) :: Double
                when isSel $
                  blitRoundedRect dst w h 1 1 (w - 1) (h - 1)
                    3 (fromIntegral ry + 1) (fromIntegral (max 2 (w - 6))) (fromIntegral (max 2 (ch - 2)))
                    3 (cpSelBg s)
                blitStyledRun dst w h 2 ry (w - 2) (ry + ch) fc ppem tx baseY fg True plPre
                blitStyledRun dst w h 2 ry (w - 2) (ry + ch) fc ppem (tx + preW) baseY fg False plRest

-- Small crisp vector disclosure triangle (right-pointing or down-pointing).
drawTriangle :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> Bool -> RGB8 -> IO ()
drawTriangle dst !w !h !cx !cy !r !down col
  | down = mapM_ (\dy ->
      let !span = max 0 (r - (dy + r) `div` 2)
      in fillRectRGBA dst w h (cx - span) (cy + dy) (2 * span + 1) 1 col) [-r `div` 2 .. r `div` 2]
  | otherwise = mapM_ (\dy ->
      let !span = max 0 (r - abs dy)
      in fillRectRGBA dst w h (cx - r `div` 2) (cy + dy) (span + 1) 1 col) [-r .. r]

-- Small crisp diamond marker (for disk-changed files in explorer).
drawDiamond :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> RGB8 -> IO ()
drawDiamond dst !w !h !cx !cy !r col =
  mapM_ (\dy ->
    let !span = max 0 (r - abs dy)
    in fillRectRGBA dst w h (cx - span) (cy + dy) (2 * span + 1) 1 col) [-r .. r]

-- Workshop artwork is a single, bundled 6 by 3 Blender atlas.
-- The transparent gutter lets the canvas show between the two cards.
renderTools :: Int -> Int -> Int -> Int -> AnnoPrefs -> Maybe BS.ByteString
renderTools cols rows cw ch p = do
  f <- fineFont
  atlas <- workshopAtlas
  let w = cw * cols
      h = ch * rows
      rail = paletteWidth*cw
      gap = cw
      unit = max 1 (ch `div` 8)
      ppem = min (labelPpem ch) (cw * 2)
      ink = (236,242,255)
      muted = (184,204,229)
      edge = (93,112,139)
      dark = (14,24,42)
      navy = (25,34,54)
      accent = (98,197,255)
      rgb (Rgb r g b) = (r,g,b)
      icons = map TbTool [TPen .. THeal] ++ [TbFill,TbCrop,TbUndo,TbRedo]
              ++ map TbTool [TMove .. TPixelate]
      cells = reverse (paletteRects cols rows cw ch p)
      bold y it = y == 0 || it == TbSize || it == TbText ToggleBold
      runs = [(bold y it,txt) | (_,y,_,_,it,txt) <- cells]
      current = slotColour p
      (hue,sat,val) = colourHSV current
  if cw <= 0 || ch <= 0 || not (fitsPixelCap maxChromePixels w h) then Nothing else
    snd $ withFineStyledRuns Nothing ppem runs $ \fc placed ->
      BI.unsafeCreate (w*h*4) $ \dst -> do
        let box x y bw bh r c = drawRoundedRectRGBA dst w h x y bw bh r c 255
            card x width bg = do
              box x 0 width h (5*unit) edge
              box (x+1) 1 (width-2) (h-2) (5*unit-1) bg
            circle x y r = drawFilledCircleRGBA dst w h (fromIntegral x) (fromIntegral y) (fromIntegral r)
            -- Round-ended detail strokes for the controls.
            line x y dx dy thick col =
              let steps = max 1 (max (abs dx) (abs dy))
              in forM_ [0..steps] $ \i ->
                   circle (x + i*dx `div` steps) (y + i*dy `div` steps) thick col
        fillRGBA dst w h Nothing
        card 0 rail dark
        when (cols > paletteWidth) (card (rail+gap) (w-rail-gap) navy)
        forM_ (zip cells placed) $ \((x,y,bw,bh,it,_),(pl,tw)) -> do
          let cx = x+bw `div` 2
              cy = y+bh `div` 2
              rad = max 1 (min bw bh `div` 5)
              inset n = box (x+n) (y+n) (bw-2*n) (bh-2*n) (max 1 (rad-n `div` 2))
              textAt tx colour =
                let base = y + round (rowBaseline f ppem 0 (fromIntegral bh))
                in blitStyledRun dst w h x y (x+bw) (y+bh) fc ppem tx base colour (bold y it) pl
              close = do
                let d = max 2 (ch `div` 5)
                line (cx-d) (cy-d) (2*d) (2*d) 1 ink
                line (cx-d) (cy+d) (2*d) (-2*d) 1 ink
              well selected colour = do
                inset 1 (if selected then accent else edge)
                when selected (inset (1+unit) dark)
                inset (if selected then 2+unit else 2) (rgb colour)
          case elemIndex it icons of
            Just i -> do
              let active = it == TbTool (apTool p) || (it == TbFill && apFill p)
                  side = max 1 (min 48 (min bw bh * 4 `div` 5))
                  rgba = scaleRGBA atlas (48*(i `mod` 6),48*(i `div` 6),48,48) side side
                  pad = if x == 0 then 2*unit else 1
                  tile n = box (x+pad+n) (y+1+n) (bw-2*unit-1-2*n) (bh-2-2*n) rad
              when active (tile 0 accent)
              tile (if active then unit else 0) (if active then (33,62,99) else navy)
              blitRgbaClipped dst w h (x+pad+(bw-2*unit-1-side) `div` 2) (cy-side `div` 2) side side rgba
            Nothing -> case it of
              TbText control -> do
                let selected = textControlActive (apLetters p) control
                when selected (inset 1 accent)
                inset (if selected then 1+unit else 1) (if selected then (33,62,99) else dark)
                case control of
                  SetAlign alignment -> do
                    let full = min (bw-8) (max 8 bh)
                        short = full*2 `div` 3
                        bar i = if even i || alignment == AlignJustify then full else short
                        start n = case alignment of
                          AlignRight -> cx + full `div` 2 - n
                          AlignCentre -> cx - n `div` 2
                          _ -> cx - full `div` 2
                    forM_ [0..3] $ \i ->
                      fillRectRGBA dst w h (start (bar i)) (cy+(2*i-3)*unit) (bar i) unit ink
                  _ -> textAt (fromIntegral cx-tw/2) ink
              TbTextSize _ -> do
                inset 1 dark
                textAt (fromIntegral cx-tw/2) ink
              TbSep | apTextOpen p && x > 12*cw -> textAt (fromIntegral cx-tw/2) ink
              TbDone -> close
              TbPickerClose -> close
              TbSep | x == 0 ->
                forM_ [0..4] $ \i -> forM_ [-1,1] $ \d ->
                  circle (cw+i*cw*3 `div` 4) (cy+unit*d) 1 muted
              TbSep -> textAt (fromIntegral x) (if y == 0 then ink else muted)
              TbHex -> do
                box x (y+1) (bw-unit) (bh-2) rad edge
                box (x+1) (y+2) (bw-unit-2) (bh-4) rad dark
                textAt (fromIntegral (x+cw)) ink
              TbSample -> do
                inset 1 (39,57,86)
                let d = max 2 (min bw bh `div` 5)
                line (cx-d) (cy+d) (2*d) (-2*d) 3 ink
                line (cx-d) (cy+d) (2*d) (-2*d) 1 dark
                line cx (cy-d) d d 1 ink
                circle (cx-d-2) (cy+d+2) 1 ink
              TbSlot slot -> well (Just slot == apPicker p) (if slot == Primary then apColor p else apSecondary p)
              TbSwatch c -> well (c == current) c
              TbSwap -> do
                box (x-unit) (y+unit) (bw-unit) (bh-2*unit) rad (39,57,86)
                forM_ [-1,1] $ \d -> do
                  let mid = cx-unit
                      row = cy-d*max 2 (bh `div` 8)
                      r = max 2 (bw `div` 4)
                  line (mid-r) row (2*r) 0 1 ink
                  line (mid+d*r) row (-d*unit*2) (-d*unit*2) 1 ink
              _ | it == TbHue || it == TbField -> do
                let slider = it == TbHue
                    band = if slider then max 2 (bh `div` 3) else bh
                    top = cy-band `div` 2
                    corner = min (band `div` 2) (3*unit)
                    fraction i n = fromIntegral i / fromIntegral (max 1 (n-1))
                    ring = max 3 (min (cw-1) (3*unit))
                    markX = x + round ((if slider then hue else sat)*fromIntegral (bw-1))
                    markY = if slider then cy else y + round ((1-val)*fromIntegral (bh-1))
                forM_ [0..band-1] $ \j -> do
                  let dy = max 0 (corner-1-min j (band-1-j))
                      cut = corner - floor (sqrt (fromIntegral (corner*corner-dy*dy) :: Double))
                  forM_ [cut..bw-cut-1] $ \i ->
                    fillRectRGBA dst w h (x+i) (top+j) 1 1
                      (rgb (spectrumColour it current (fraction i bw) (fraction j band)))
                circle markX markY (ring+1) dark
                circle markX markY ring ink
                circle markX markY (ring-2) (rgb (if slider then spectrumColour TbHue current hue 0 else current))
              _ -> do
                when (it == TbSizeUp) (box (2*unit) y (rail-4*unit) bh 4 navy)
                textAt (fromIntegral cx - tw/2) ink
