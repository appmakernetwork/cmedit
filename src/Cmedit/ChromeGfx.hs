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
  , renderTools, withPixelMenu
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
  , buildExplorerSpecs
  , buildVScrollSpec
  , buildHScrollSpec
  , buildDropdownMenuSpec
  , buildTextCtxMenuSpec
  , buildCompleteSpec
    -- * Pure/ST rasterisers sharing 'FineCache'
  , renderChromeKey
  , renderCompletePopup
  ) where

import Control.Monad (forM_, when)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (elemIndex, foldl')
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
  ( blitRgbaClipped, drawFilledCircleRGBA, drawRoundedRectRGBA, fillRGBA
  , fillRectRGBA, fitsPixelCap )
import Cmedit.ImageEdit (TextControl(..), LetterAlign(..), textControlActive, AnnoPrefs(..), Rgb(..), TbItem(..), paletteRects, paletteWidth, colourHSV, spectrumColour, slotColour, Tool(..), ColourSlot(..))
import Cmedit.Icons (IconKind(..), iconKindFor)
import Cmedit.Menu (Menu(..), MenuEntry(..), MenuState(..), parseMnemonic)
import Cmedit.Render (FileKind(..), Theme(..), statusMessage, fileKind, fileKindStyle, isDarkTheme, themeFor)
import Cmedit.TextBuffer (lineCount)
import Cmedit.ProseStrip (ProseMetrics(..), ProseLineKind(..), isMarkdownPath, proseLineHeight, proseLineKind)
import Cmedit.TextBuffer (getLine')
import Cmedit.Types (Color(..), Style(..), attrBold, attrNone)
import Cmedit.Width (strCells, takeCells)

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
  :: Maybe FineCache
  -> (IconKind -> Int -> Maybe BS.ByteString)
  -> ChromeKey
  -> (Maybe FineCache, Maybe BS.ByteString)
renderChromeKey mfc getIcon key = case key of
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
