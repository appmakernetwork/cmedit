{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Editing a picture: the pure model behind the image view's edit mode
-- (Edit ▸ Edit Image, @e@). Four kinds of edit share one unified linear undo
-- history ('EditHist'): vector annotations drawn over the picture, local pixel
-- retouches (Clone stamp, Healing brush, Spot Heal via "Cmedit.ImageRetouch"),
-- lossless axis-aligned turns/flips ("Cmedit.ImageTransform"), and destructive
-- whole-picture changes (Crop/Straighten via "Cmedit.ImageCrop", Resize, or a
-- turn that had to flatten vector annotations first).
--
-- __Vector annotations ('StepAnno').__ Stored in the picture's /full-resolution
-- source pixels/, so they stay sharp through zoom and pan and are painted over
-- the base wherever needed (display overlay, half-block cell picture, or full
-- save/copy). They stay editable vectors until a crop, resize, turn, or an
-- intersecting retouch stroke flattens them.
--
-- __Pixel retouches ('StepRetouch').__ Clone and Heal strokes act on the
-- /presented/ picture (base composited with vector annotations) via
-- 'applyRetouchOnPresented': the stroke reads the presented pixels, rendered
-- only over what it reads, and only the drawings that paint inside its write
-- box (plus any drawing under one of those that overlaps it, for z-order)
-- are baked into the base; every other annotation stays a vector in its
-- place. 'StepRetouch' carries the baked annotations with their indices
-- alongside @(before, after)@ patches over just the tiles that changed, so
-- undo/redo stays one step. When the first pixel edit collapses an animated
-- GIF to one frame, the original frame list is kept with the step so undo
-- restores it.
--
-- __Whole-picture transforms ('StepTurn', 'StepBase').__ Turns and flips with
-- no annotations on top record a zero-pixel 'StepTurn' undone by 'inverseTurn'
-- (preserving animated frames if the first turn froze a GIF). Crops, resizes,
-- and turns that flatten annotations record a 'StepBase' snapshot of the prior
-- base and annotation list, capped at 'maxCropSnaps'.
--
-- __Drawing__ goes through the vector rasteriser ("Cmedit.Raster") rather
-- than ad-hoc pixel loops, so strokes, joins, arrow heads and text are
-- antialiased exactly like an SVG's. 'renderLayers' rasterises only the
-- annotations' device bounding box, in bands of at most 'bandPixels', and
-- 'compositeBS' / 'flattenOnto' paint the bands over the base with
-- straight-alpha "over". A save is never silently truncated: 'flattenOnto'
-- is a 'Left' when the rasteriser ran out of budget or dropped a command.
-- Live Clone/Heal previews read the presented picture tile by tile
-- ('presentedTile', cached by the driver) so drawings copy and heal as
-- presented without the whole picture ever being flattened for them.
--
-- __Undo ('EditHist').__ Both 'adUndo' and 'adRedo' are strictly bounded
-- 'Seq' stacks ('maxEditSteps', 'maxCropSnaps', 'maxRetouchBytes'); trimming
-- evicts oldest steps from the tail and never drops the step just pushed.
-- Heavy undo/redo steps ('editUndoNeedsJob' / 'editRedoNeedsJob') can be
-- routed through a cancellable background job and finished with
-- 'finishUndoWithBase'. Each edit carries a monotonic state id so 'savedKey'
-- tracks the exact saved point across branching and eviction.
--
-- Leaf-ish: imports the geometry, scene, rasteriser, font and image modules
-- only, so "Cmedit.EditorState" can hold an 'AnnoDoc' without a cycle.
module Cmedit.ImageEdit
  ( -- * Tools
    Tool(..)
  , allTools
  , toolKey
  , toolForKey
  , toolName
  , toolFullName
  , toolDrags
  , toolIsRetouch
  , toolHasBrush
    -- * Colours
  , Rgb(..)
  , palette
  , colorName
  , rgbHex
  , parseHexColor
  , contrastOn
    -- * Preferences (tool, colour, size)
  , AnnoPrefs(..)
  , LetterStyle(..), LetterFamily(..), LetterAlign(..), LetterOutline(..)
  , TextControl(..), applyTextControl, textControlActive, defaultLetterStyle
  , defaultAnnoPrefs
  , minSize
  , maxSize
  , sizeSteps
  , setSize
  , stepSize
  , cycleColor
  , pickColor
  , textSizeFactor
  , badgeRadiusFactor
  , textPx
  , badgeRadiusPx
  , retouchHardness
  , retouchRadius
  , retouchRadiusFor
  , toolWidth
  , toolBrushRadius
    -- * Annotations and retouch source
  , Shape(..)
  , shapeTool
  , Anno(..)
  , RetouchSrc(..)
  , retouchOpFor
  , retouchSourcePin
  , Draft(..), displayItems, textHit, textStop, moveTextLine, replaceText
  , AnnoDoc(..)
  , emptyAnnoDoc
  , annoDirty
  , annoPinned
  , annoBaseFixed
  , annoEdited
  , annoVisible
  , annoItemsKey
  , savedKey
  , annoCommit, selectAt, changeSelected, moveAnno
  , annoUndo
  , annoRedo
  , annoMarkSaved
  , annoNeedsFont
  , annoTouch
  , annoTouchHover
  , nextCounter
  , maxAnnotations
  , maxPenPoints
  , maxTextChars
    -- * Unified linear edit history
  , BaseImg(..)
  , StepLabel(..)
  , stepLabelText
  , turnName
  , StepKind(..)
  , EditStep(..)
  , EditHist(..)
  , emptyEditHist
  , UndoOutcome(..)
  , UndoWork(..)
  , retouchSyncPixelsMax
  , maxCropSnaps
  , maxRetouchBytes
  , maxEditSteps
  , patchBytes
  , stepBytes
  , stepSnaps
  , pushEditHistWithin
  , pushEditHist
  , canUndo
  , canRedo
  , nextUndoLabel
  , nextRedoLabel
  , editUndo
  , editRedo
  , editUndoNeedsJob
  , editRedoNeedsJob
  , finishUndoWithBase
  , RetouchApplied(..)
  , applyRetouchOnPresented
  , presentedImage
  , presentedTilePx
  , presentedCmds
  , presentedTilesFor
  , presentedTileRect
  , presentedTile
  , assembleRegion
  , presentedRegion
  , changedRects
  , removeBaked
  , restoreBaked
  , annoDeviceBox
  , retouchCommitted
  , retouchCommittedFlag
  , retouchCommittedBakedFlag
  , cropCommitted
  , resizeCommitted
  , turnCommitted
  , turnCommittedFrames
  , baseCommitted
  , applyTurnToBase
  , applyTurnToBaseWith
  , applyPatchToBase
  , applyPatchToBaseWith
    -- * The crop frame being set
  , CropDraft(..)
  , CropDrag(..)
  , cropStart
  , cropEffective
  , cropPending
  , cropDragging
  , cropRotate
  , cropReset
  , cropGrab
  , cropPress
  , cropPressWith
  , cropDragTo
  , cropDragWith
  , cropRelease
  , cropReleaseWith
  , cropEndDrag
  , cropTurning
  , cropMove
  , cropHandleTol
  , cropTurnReach
  , cropCmds
  , hasDraftLayer
  , hasHoverBrush
  , hasDraftLayerFor
  , hoverPreviewSpec
  , staticDraftLayerCmds, textCaretCmds
  , hoverLayerCmdGroups
  , draftLayerCmdsWith
  , draftLayerCmds
  , brushOutlineCmds
  , sourceCrosshairCmds
  , brushSpriteImage
  , crosshairSpriteImage
  , clipHoverPlace
  , cropRGBA
  , rgbaHasTransparent
  , hoverCellBoxes
  , mergeCellBoxes
  , retouchPreviewTiles
  , retouchPreviewTilesWith
  , retouchStrokePreviewTiles
  , retouchPatchPreviewTiles
  , pendingRetouchCmds
    -- * Drafts (a drag or a text entry in progress)
  , constrainEnd
  , draftAnno
  , dragStep
  , dragStepRetouch
  , finishDrag
    -- * Fonts
  , AnnoFont(..)
  , FontState(..)
  , fontOf
    -- * Drawing and eyedropper
  , annoCmds
  , annosCmds
  , draftCmds
  , cropView
  , renderLayers
  , compositeBS
  , flattenOnto
  , sampleCompositedRgb
  , bandPixels
    -- * Saving
  , SaveFmt(..)
  , saveFmtForPath
  , saveFmtName
  , writableSource
    -- * Toolbar
  , TbItem(..)
  , paletteCells, paletteRects, colourHSV, paletteSize, paletteWidth, paletteHeight, ColourSlot(..)
  , chooseColour, slotColour, imageSwatches, spectrumColour, resizeAnno
  , TbCell
  , CropBar(..)
  , cropBarOf
  , toolbarLayout
  , toolbarHit
  , cropKey
  ) where

import Control.Monad (forM_, when)
import Control.Monad.ST (ST, runST)
import Data.Array.Base (unsafeAt, unsafeRead, unsafeWrite, unsafeFreeze)
import Data.Array.ST (STUArray, newArray_)
import Data.Array.Unboxed (UArray, bounds)
import Data.Array.MArray (thaw)
import Data.Bits (shiftL, (.|.), (.&.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import Data.Char (isHexDigit, digitToInt, toLower, toUpper)
import Data.Foldable (toList)
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (sortOn, findIndex, foldl', foldl1', partition)
import Data.Maybe (fromMaybe, isJust, isNothing, mapMaybe)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T
import Data.Word (Word8)
import Foreign.Marshal.Utils (copyBytes)
import Foreign.Ptr (Ptr, castPtr, plusPtr)
import Foreign.Storable (peekByteOff, pokeByteOff)
import Numeric (showHex)
import System.FilePath (takeExtension)

import Cmedit.Font (Font, fontMatrix, fontAscent, fontDescent, fontLineGap, glyphAdvance, glyphKerning, glyphGposKerning, glyphForChar, glyphPath, glyphHinter)
import Cmedit.Geom
import Cmedit.Image (Image(..), maxPixels, scaleRGBA)
import Cmedit.ImageCrop
import Cmedit.ImageRetouch
  ( Brush(..), RetouchOp(..), Patch(..), maxBrushRadius, maxHealBrushRadius, maxStrokePoints
  , checkFilterBox, checkStrokeBox, strokeBoxFits, retouchReadWriteRect, sourceOffset, sourcePointForOffset, sourcePointAt
  , applyRetouch, applyRetouchAfterWith, retouchRegions, clonePreview, extractPatch, applyPatch, applyPatches
  , applyPatchInPlace, patchEmpty )
import Cmedit.ImageTransform (Turn(..), TransformOp(..), inverseTurn, applyTurn, transformCost, transformSyncCostMax)
import Cmedit.Raster (RenderOpts(..), RenderStats(..), defaultRenderOpts, renderScene, renderBandsOverST, cmdsBounds
  , cmdBounds, cmdsPaintInRect, cmdsOverlapInRect, renderTileOverBase)
import Cmedit.Scene
import Cmedit.Width (strCells)

------------------------------------------------------------------------------
-- Tools

-- | The drawing and retouching tools, in toolbar order.
data Tool
  = TPen       -- ^ Freehand line.
  | TMarker    -- ^ Wide translucent highlighter.
  | TLine
  | TArrow
  | TRect      -- ^ A box (outline, or filled with the fill toggle).
  | TEllipse   -- ^ An oval (likewise).
  | TText      -- ^ A typed message.
  | TCounter   -- ^ A numbered badge: 1, 2, 3, ... in click order.
  | TClone     -- ^ Clone stamp: copies base pixels from an aligned source.
  | THeal      -- ^ Healing brush: seamless Poisson clone from source, or auto spot heal.
  | TMove | TEraser | TBlur | TPixelate
  deriving (Eq, Show, Enum, Bounded)

allTools :: [Tool]
allTools = [minBound .. maxBound]

-- | The tool's single-key mnemonic (also underlined in the toolbar when it
-- appears in the label; @s@ for Stamp/Clone matches Photoshop, @h@ for Heal).
toolKey :: Tool -> Char
toolKey t = case t of
  TPen -> 'p'; TMarker -> 'm'; TLine -> 'l'; TArrow -> 'a'
  TRect -> 'r'; TEllipse -> 'o'; TText -> 't'; TCounter -> 'n'
  TClone -> 's'; THeal -> 'h'
  TMove -> 'v'; TEraser -> 'd'; TBlur -> 'b'; TPixelate -> 'i'

toolForKey :: Char -> Maybe Tool
toolForKey c = lookup (toLower c) [ (toolKey t, t) | t <- allTools ]

toolName :: Tool -> Text
toolName t = case t of
  TPen -> "Pen"; TMarker -> "Marker"; TLine -> "Line"; TArrow -> "Arrow"
  TRect -> "Rect"; TEllipse -> "Oval"; TText -> "Text"; TCounter -> "Num"
  TClone -> "Clone"; THeal -> "Heal"
  TMove -> "Move"; TEraser -> "Eraser"; TBlur -> "Blur"; TPixelate -> "Pixelate"

-- | Full human-readable tool name for undo/redo labels and status messages
-- (keeps compact @"Num"@ in the toolbar).
toolFullName :: Tool -> Text
toolFullName TCounter = "Number"
toolFullName t        = toolName t

-- | Does the tool draw by dragging (as opposed to a click: text, badges)?
toolDrags :: Tool -> Bool
toolDrags t = t `notElem` [TText, TCounter, TEraser]

-- | Is this a pixel-retouching tool (Clone or Heal, acting on the presented picture)?
toolIsRetouch :: Tool -> Bool
toolIsRetouch t = t == TClone || t == THeal

-- | Does the tool paint with a circular brush footprint previewed under the
-- pointer while hovering?
toolHasBrush :: Tool -> Bool
toolHasBrush t = case t of
  TPen    -> True
  TMarker -> True
  TClone  -> True
  THeal   -> True
  _       -> False

------------------------------------------------------------------------------
-- Colours

data Rgb = Rgb !Word8 !Word8 !Word8
  deriving (Eq, Show)

-- | The swatches, in toolbar order.
palette :: [Rgb]
palette = map snd paletteNamed

paletteNamed :: [(Text, Rgb)]
paletteNamed =
  [ ("red",    Rgb 0xE5 0x39 0x35)
  , ("orange", Rgb 0xFB 0x8C 0x00)
  , ("yellow", Rgb 0xFD 0xD8 0x35)
  , ("green",  Rgb 0x43 0xA0 0x47)
  , ("blue",   Rgb 0x1E 0x88 0xE5)
  , ("purple", Rgb 0x8E 0x24 0xAA)
  , ("black",  Rgb 0x00 0x00 0x00)
  , ("white",  Rgb 0xFF 0xFF 0xFF) ]

-- | A palette colour's name, or its hex form.
colorName :: Rgb -> Text
colorName c = maybe (rgbHex c) fst (lookupBy c paletteNamed)
  where lookupBy x = foldr (\p r -> if snd p == x then Just p else r) Nothing

rgbHex :: Rgb -> Text
rgbHex (Rgb r g b) = T.pack ('#' : concatMap hex2 [r, g, b])
  where hex2 w = let s = showHex w "" in if length s < 2 then '0' : s else s

-- | @#rrggbb@ or @#rgb@, with or without the @#@, surrounding blanks allowed.
parseHexColor :: Text -> Maybe Rgb
parseHexColor t0 =
  let t = T.unpack (T.strip t0)
      ds = case t of ('#' : r) -> r; r -> r
      byte a b = fromIntegral (digitToInt a * 16 + digitToInt b)
  in if not (all isHexDigit ds) then Nothing else case ds of
       [r1, r2, g1, g2, b1, b2] -> Just (Rgb (byte r1 r2) (byte g1 g2) (byte b1 b2))
       [r, g, b] -> Just (Rgb (byte r r) (byte g g) (byte b b))
       _ -> Nothing

-- | Black or white, whichever reads on this colour.
contrastOn :: Rgb -> Rgb
contrastOn (Rgb r g b) =
  let l = 0.299 * fromIntegral r + 0.587 * fromIntegral g + 0.114 * fromIntegral b :: Double
  in if l > 150 then Rgb 0 0 0 else Rgb 255 255 255

toColor :: Rgb -> Double -> Color
toColor (Rgb r g b) a = Color (fromIntegral r / 255) (fromIntegral g / 255) (fromIntegral b / 255) a

------------------------------------------------------------------------------
-- Preferences

data LetterFamily = SystemSans | SystemSerif | EditorFine | EditorMono
  deriving (Eq, Show)
data LetterAlign = AlignLeft | AlignCentre | AlignRight | AlignJustify
  deriving (Eq, Show)
data LetterOutline = OutlineAuto | OutlineOff | OutlineBlack | OutlineWhite
  deriving (Eq, Show)

-- Style is stored with each drawing. It contains no font objects or paths.
data LetterStyle = LetterStyle
  { lsFamily   :: !LetterFamily
  , lsBold     :: !Bool
  , lsItalic   :: !Bool
  , lsAlign    :: !LetterAlign
  , lsOutline  :: !LetterOutline
  , lsStroke   :: !Int -- percent of em
  , lsKern     :: !Bool
  , lsTracking :: !Int -- percent of em between letters
  } deriving (Eq, Show)

defaultLetterStyle :: LetterStyle
defaultLetterStyle = LetterStyle SystemSans True False AlignLeft OutlineAuto 10 True 0

data TextControl = SetFamily !LetterFamily | ToggleBold | ToggleItalic
                 | SetAlign !LetterAlign | SetOutline !LetterOutline | StrokeStep !Int
                 | ToggleKern | TrackingStep !Int | ResetLetters
  deriving (Eq, Show)

applyTextControl :: TextControl -> LetterStyle -> LetterStyle
applyTextControl control st = case control of
  SetFamily family -> st { lsFamily = family }
  ToggleBold -> st { lsBold = not (lsBold st) }
  ToggleItalic -> st { lsItalic = not (lsItalic st) }
  SetAlign a -> st { lsAlign = a }
  SetOutline o -> st { lsOutline = o }
  StrokeStep d -> st { lsStroke = max 2 (min 30 (lsStroke st+d))
                     , lsOutline = if lsOutline st == OutlineOff then OutlineAuto else lsOutline st }
  ToggleKern -> st { lsKern = not (lsKern st) }
  TrackingStep d -> st { lsTracking = max (-10) (min 50 (lsTracking st+d)) }
  ResetLetters -> defaultLetterStyle

textControlActive :: LetterStyle -> TextControl -> Bool
textControlActive st control = case control of
  SetFamily family -> family == lsFamily st
  ToggleBold -> lsBold st
  ToggleItalic -> lsItalic st
  SetAlign a -> a == lsAlign st
  SetOutline o -> o == lsOutline st
  ToggleKern -> lsKern st
  _ -> False

data ColourSlot = Primary | Secondary deriving (Eq, Show)

-- | Tools and colour preferences carry from one picture to the next.

data AnnoPrefs = AnnoPrefs
  { apTool   :: !Tool
  , apSecondary :: !Rgb
  , apTextOpen :: !Bool
  , apLetters :: !LetterStyle
  , apPicker :: !(Maybe ColourSlot)
  , apSampling :: !Bool
  , apRecent :: !(Seq Rgb)
  , apSamples :: !(Seq Rgb)
  , apColor  :: !Rgb
  , apSize   :: !Int          -- ^ 'minSize' .. 'maxSize'.
  , apFill   :: !Bool         -- ^ Rect and Oval draw filled.
  , apCustom :: !(Maybe Rgb)  -- ^ The last custom colour, kept as an extra swatch.
  } deriving (Eq, Show)

defaultAnnoPrefs :: AnnoPrefs
defaultAnnoPrefs = AnnoPrefs
  { apTool = TArrow, apColor = head palette, apSecondary = Rgb 76 208 255
  , apTextOpen = False, apLetters = defaultLetterStyle
  , apPicker = Nothing, apSampling = False, apRecent = Seq.empty, apSamples = Seq.empty
  , apSize = 3, apFill = False, apCustom = Nothing }

minSize, maxSize :: Int
minSize = 1
maxSize = 250

-- | Accelerating size ladder in full-resolution picture pixels:
-- @+/-1@ up to 10, @+/-2@ up to 20, @+/-5@ up to 50, @+/-10@ up to 100,
-- @+/-25@ up to 250.
sizeSteps :: [Int]
sizeSteps = [1 .. 10] ++ [12, 14 .. 20] ++ [25, 30 .. 50] ++ [60, 70 .. 100] ++ [125, 150 .. 250]

setSize :: Int -> AnnoPrefs -> AnnoPrefs
setSize n p = p { apSize = max minSize (min maxSize n) }

-- | Step the size up (@d > 0@) or down (@d < 0@) by @abs d@ notches along
-- 'sizeSteps', clamped to @['minSize', 'maxSize']@. Off-ladder values snap to
-- the next stop in the requested direction.
stepSize :: Int -> AnnoPrefs -> AnnoPrefs
stepSize d p
  | d > 0     = go stepUp d p
  | d < 0     = go stepDown (-d) p
  | otherwise = setSize (apSize p) p
  where
    go _ 0 !q = q
    go f !k !q = go f (k - 1) (f q)
    stepUp q = case dropWhile (<= apSize q) sizeSteps of
      (s : _) -> setSize s q
      []      -> setSize maxSize q
    stepDown q = case reverse (takeWhile (< apSize q) sizeSteps) of
      (s : _) -> setSize s q
      []      -> setSize minSize q

-- | The swatches the toolbar shows and @c@ cycles through: the palette, then
-- the custom colour when there is one.
swatches :: AnnoPrefs -> [Rgb]
swatches p = palette ++ maybe [] (\c -> [ c | c `notElem` palette ]) (apCustom p)

cycleColor :: Int -> AnnoPrefs -> AnnoPrefs
cycleColor d p =
  let sw = swatches p
      n = length sw
      i = fromMaybe (-1) (findIndex (== apColor p) sw)
  in p { apColor = sw !! ((i + d) `mod` n) }

-- | Make a colour current; one not in the palette becomes the custom swatch.
pickColor :: Rgb -> AnnoPrefs -> AnnoPrefs
pickColor c p = rememberColour c p { apColor = c, apCustom = if c `elem` palette then apCustom p else Just c }

-- Sizes are measured directly in /full-resolution picture pixels/ (raw image
-- pixels), independent of zoom and of reduced-scale JPEG decode: a size-10
-- stroke is always 10 picture pixels wide whether drawn zoomed out or zoomed
-- way in.

clampSizePx :: Int -> Double
clampSizePx n = fromIntegral (max minSize (min maxSize n))

-- | Text em-height per size pixel: at default size 3 this gives 18 px
-- (comparable to the previous 17 px default at 1:1 zoom) and keeps text
-- proportionate to stroke widths across 1..250 px.
textSizeFactor :: Double
textSizeFactor = 6.0

-- | Number-badge disc radius per size pixel: at default size 3 this gives
-- 12 px radius (matching the previous 12 px default at 1:1 zoom).
badgeRadiusFactor :: Double
badgeRadiusFactor = 4.0

textPx, badgeRadiusPx :: Int -> Double
textPx n        = clampSizePx n * textSizeFactor
badgeRadiusPx n = clampSizePx n * badgeRadiusFactor

-- | Fixed soft brush edge for clone stamp and healing brush (0 = softest,
-- 1 = hard 1 px rim). 0.55 feathers smoothly without looking blurry.
retouchHardness :: Double
retouchHardness = 0.55

-- | Retouch brush radius in full-resolution source pixels (brush diameter =
-- 'apSize' px, radius = @apSize / 2@), clamped to the retouch engine's
-- '[1, maxBrushRadius]' bounds.
retouchRadius :: AnnoPrefs -> Double
retouchRadius p =
  min maxBrushRadius (max 1.0 (clampSizePx (apSize p) / 2))

-- | Retouch brush radius for a specific tool and JPEG decode denominator @den@.
-- Floors at @den@ full-resolution pixels (= 1 decoded pixel, matching the
-- @max 1.0 (r / den)@ floor in 'applyRetouchOnPresented' and live previews)
-- and clamps 'THeal' so its decoded radius never exceeds 'maxHealBrushRadius'
-- (and 'TClone' to 'maxBrushRadius'). At 'maxSize' = 250 (radius 125 px) both
-- caps allow the full brush without clamping.
retouchRadiusFor :: Tool -> Int -> AnnoPrefs -> Double
retouchRadiusFor t den0 p =
  let !denD = fromIntegral (max 1 den0) :: Double
      !r    = max denD (retouchRadius p)
  in case t of
       THeal -> min r (maxHealBrushRadius * denD)
       _     -> min r (maxBrushRadius * denD)

-- | The size an annotation made now gets, in full-resolution picture pixels
-- (independent of zoom):
--
-- * Pen, Line, Arrow, Rect, Oval: stroke width = @size@ px.
-- * Marker: brush diameter = @size@ px.
-- * Clone, Heal: brush radius = @max 1 (size / 2)@ px (see 'retouchRadiusFor'
--   for the decoded-pixel floor and retouch caps).
-- * Text: font em-height = 'textSizeFactor' * @size@ px (6x).
-- * Number badge: disc radius = 'badgeRadiusFactor' * @size@ px (4x).
toolWidth :: AnnoPrefs -> Tool -> Double
toolWidth p t = case t of
  TClone   -> retouchRadius p
  THeal    -> retouchRadius p
  TMarker  -> clampSizePx (apSize p)
  TText    -> textPx (apSize p)
  TCounter -> badgeRadiusPx (apSize p)
  _        -> clampSizePx (apSize p)

-- | Circular brush footprint radius in full-resolution source pixels for tools
-- that have a brush ('toolHasBrush'), matching the actual painted footprint at
-- decode denominator @den@ (independent of zoom).
toolBrushRadius :: AnnoPrefs -> Tool -> Int -> Maybe Double
toolBrushRadius p t den = case t of
  TClone  -> Just (retouchRadiusFor TClone den p)
  THeal   -> Just (retouchRadiusFor THeal den p)
  TPen    -> Just (toolWidth p TPen / 2)
  TMarker -> Just (toolWidth p TMarker / 2)
  _       -> Nothing

------------------------------------------------------------------------------
-- Annotations

data Shape
  = SPen ![Pt]                -- ^ Freehand, in drawing order.
  | SMarker ![Pt]
  | SLine !Pt !Pt
  | SArrow !Pt !Pt            -- ^ Tail, then the point the head touches.
  | SRect !Pt !Pt !Bool       -- ^ Opposite corners; filled?
  | SEllipse !Pt !Pt !Bool    -- ^ The bounding box's corners; filled?
  | SText !Pt !Text !LetterStyle -- ^ Alignment anchor of the first line; lines split on @\\n@.
  | SCounter !Pt !Int         -- ^ Centre, number.
  deriving (Eq, Show)

-- | The tool that drew a shape (for undo/redo labels).
shapeTool :: Shape -> Tool
shapeTool = \case
  SPen {}     -> TPen
  SMarker {}  -> TMarker
  SLine {}    -> TLine
  SArrow {}   -> TArrow
  SRect {}    -> TRect
  SEllipse {} -> TEllipse
  SText {}    -> TText
  SCounter {} -> TCounter

-- | One committed annotation. 'anWidth' is the stroke width, the text size
-- or the badge radius, in source pixels.
data Anno = Anno
  { anId    :: !Int
  , anShape :: !Shape
  , anColor :: !Rgb
  , anWidth :: !Double
  } deriving (Eq, Show)

-- | Sampled source state for Clone and Heal (aligned sampling, Photoshop style):
--
-- * 'SrcPoint' @s@: the user just sampled @s@; the first stroke starting at
--   @d0@ locks the offset @off = sourceOffset s d0@ (so @d0 + off == s@) and
--   transitions to 'SrcAligned' @off@.
-- * 'SrcAligned' @off@: subsequent strokes reuse @off@ until re-sampled or
--   cleared.
data RetouchSrc
  = SrcPoint !Pt
  | SrcAligned !(Double, Double)
  deriving (Eq, Show)

-- | Resolve the 'RetouchOp' and updated 'RetouchSrc' for a stroke starting at
-- @startPt@ (full-resolution source pixels). Returns 'Nothing' for 'TClone'
-- when no source is set (or for non-retouch tools).
retouchOpFor :: Tool -> Maybe RetouchSrc -> Pt -> Maybe (RetouchOp, Maybe RetouchSrc)
retouchOpFor TClone msrc startPt = case msrc of
  Nothing               -> Nothing
  Just (SrcPoint s)     -> let !off = sourceOffset s startPt in Just (OpClone off, Just (SrcAligned off))
  Just (SrcAligned off) -> Just (OpClone off, Just (SrcAligned off))
retouchOpFor THeal msrc startPt = case msrc of
  Nothing               -> Just (OpSpot, Nothing)
  Just (SrcPoint s)     -> let !off = sourceOffset s startPt in Just (OpHeal off, Just (SrcAligned off))
  Just (SrcAligned off) -> Just (OpHeal off, Just (SrcAligned off))
retouchOpFor _ _ _ = Nothing

-- | The stationary source marker point when a source has just been sampled
-- (before the first stroke locks its aligned offset).
retouchSourcePin :: AnnoDoc -> Maybe Pt
retouchSourcePin ad = case adSrc ad of
  Just (SrcPoint pt) -> Just pt
  _                  -> Nothing

-- | An operation in progress.
data Draft
  = DDrag
      { drTool  :: !Tool
      , drFrom  :: !Pt
      , drTo    :: !Pt
      , drPts   :: ![Pt]    -- ^ Freehand points, newest first.
      , drNPts  :: !Int
      , drScale :: !Double  -- ^ Terminal pixels per source pixel when it began.
      , drSnap  :: !Bool    -- ^ Shift/Ctrl held: 45° lines, squares, circles.
      }
  | DText
      { drAt    :: !Pt
      , drText  :: !Text
      , drCursor :: !Int   -- Character offset, including line breaks.
      , drGoalX :: !(Maybe Double) -- Preferred x across consecutive vertical moves.
      , drOriginal :: !(Maybe (Int,Int,Double)) -- Index, size setting and exact resized width.
      , drScale :: !Double
      }
  | DRetouch
      { drRTool      :: !Tool        -- ^ 'TClone' or 'THeal'.
      , drRTo        :: !Pt          -- ^ Current pointer position (source pixels).
      , drRPts       :: ![Pt]        -- ^ Stroke polyline points, newest first (source pixels).
      , drRNPts      :: !Int
      , drRScale     :: !Double      -- ^ Terminal pixels per source pixel when it began.
      , drRRadius    :: !Double      -- ^ Brush radius in full-resolution source pixels.
      , drROp        :: !RetouchOp   -- ^ Resolved op (with aligned offset in source pixels).
      , drRCommitSrc :: !(Maybe RetouchSrc)
        -- ^ Source state to commit to 'adSrc' when this stroke lands (keeps
        -- 'SrcPoint' intact if cancelled or failed).
      , drRBounds    :: !(Double, Double, Double, Double)
        -- ^ Running @(minX, minY, maxX, maxY)@ of 'drRPts' in source pixels.
      , drRCapped    :: !Bool
        -- ^ True once growing the stroke further would exceed the area cap.
      }
  deriving (Eq, Show)

------------------------------------------------------------------------------
-- Unified linear edit history

-- | A base picture: what 'Cmedit.EditorState.ImageDoc' shows and samples,
-- kept whole so undo and redo can swap it back in.
data BaseImg = BaseImg
  { biImage   :: !Image
  , biFrames  :: ![(Image, Int)]
  , biFrame   :: !Int
  , biFull    :: !(Int, Int)
  , biDen     :: !Int
  , biBaseDen :: !Int
  }

instance Show BaseImg where
  show b = "BaseImg " ++ show (biFull b) ++ " 1/" ++ show (biDen b)

-- | Human-readable label for a history step (used in status messages and
-- context-menu rows like "Undo Heal" or "Undo Rotate Right 90°").
data StepLabel
  = LblAnno !Tool
  | LblClone
  | LblHeal
  | LblCrop
  | LblResize
  | LblTurn !Turn
  deriving (Eq, Show)

stepLabelText :: StepLabel -> Text
stepLabelText = \case
  LblAnno t -> toolFullName t
  LblClone  -> "Clone"
  LblHeal   -> "Heal"
  LblCrop   -> "Crop"
  LblResize -> "Resize"
  LblTurn t -> turnName t

turnName :: Turn -> Text
turnName = \case
  TurnCW  -> "Rotate Right 90\x00B0"
  TurnCCW -> "Rotate Left 90\x00B0"
  Turn180 -> "Rotate 180\x00B0"
  FlipH   -> "Flip Horizontal"
  FlipV   -> "Flip Vertical"

-- | Payload of one step in the linear edit history.
--
-- * 'StepAnno': vector annotation appended to 'adItems'.
-- * 'StepRetouch': before/after pixel patches over the rectangles the stroke
--   changed, together with the annotations baked into the base by this
--   stroke, each with its index in 'adItems' before it (empty when none
--   painted where the stroke wrote). Undo restores the before patches and
--   puts the baked annotations back at their places; redo removes them
--   again and applies the after patches.
-- * 'StepBase': whole-picture snapshot on the other side of a destructive
--   base change (crop, resize, or a turn that had to flatten annotations).
--   In 'adUndo' it holds the pre-edit @(base, items)@; when undone, the
--   current @(base, items)@ is pushed to 'adRedo' in the same shape.
-- * 'StepTurn': lossless axis-aligned turn/flip with no annotations flattened;
--   holds zero pixel memory and undoes via 'inverseTurn'.
data StepKind
  = StepAnno !Anno
  | StepChange !Int !Anno !(Maybe Anno)
  | StepRetouch ![Patch] ![Patch] !(Seq (Int, Anno)) !(Maybe ([(Image, Int)], Int))
  | StepBase !BaseImg !(Seq Anno)
  | StepTurn !Turn !(Maybe ([(Image, Int)], Int))
  deriving (Show)

-- | One step in the ordered undo/redo history, carrying the monotonic state
-- ids immediately before and after it so 'savedKey' stays exact across all
-- step kinds, branching, and eviction.
data EditStep = EditStep
  { esBefore :: !Int
  , esAfter  :: !Int
  , esLabel  :: !StepLabel
  , esKind   :: !StepKind
  } deriving (Show)

-- | A strictly bounded history stack (most recent step at the head), keeping
-- O(1) snapshot and patch-byte counters so eviction is structural at push
-- time (via 'Seq.viewr', never a lazy list).
data EditHist = EditHist
  { ehSteps :: !(Seq EditStep)
  , ehSnaps :: !Int
  , ehBytes :: !Int
  } deriving (Show)

emptyEditHist :: EditHist
emptyEditHist = EditHist Seq.empty 0 0

-- | Maximum whole-image base snapshots ('StepBase': crop, resize, or
-- flattened turn) retained per history stack.
maxCropSnaps :: Int
maxCropSnaps = 3

-- | Total RGBA byte budget for retouch before/after patches per history stack
-- (64 MiB). When pushing a retouch pushes the stack over this budget, oldest
-- steps are evicted structurally from the tail until the budget holds.
maxRetouchBytes :: Int
maxRetouchBytes = 64 * 1024 * 1024

-- | Maximum total steps per history stack (undo or redo): a round number
-- the status bar and manual can quote, above 'maxAnnotations' so every
-- annotation a picture may hold can still be undone one by one.
maxEditSteps :: Int
maxEditSteps = 2500

patchBytes :: Patch -> Int
patchBytes p = max 0 (pW p) * max 0 (pH p) * 4

stepBytes :: EditStep -> Int
stepBytes st = case esKind st of
  -- Transformed freehand strokes own new point lists. Charge an estimate
  -- against the existing byte budget as well as the structural step cap.
  StepChange _ a _ -> case anShape a of
    SPen ps -> 48 * length ps
    SMarker ps -> 48 * length ps
    _ -> 0
  StepRetouch bs as _ _ -> sum (map patchBytes bs) + sum (map patchBytes as)
  _                   -> 0

stepSnaps :: EditStep -> Int
stepSnaps st = case esKind st of
  StepBase {}                -> 1
  StepRetouch _ _ _ (Just _) -> 1
  StepTurn _ (Just _)        -> 1
  _                          -> 0

-- | Push a step onto a bounded 'EditHist', structurally dropping oldest steps
-- from the tail whenever total steps, base snapshots, or patch bytes exceed
-- the given caps. Never evicts the newly pushed step itself (when
-- @maxSteps >= 1@). Returns the updated history and whether any older step was
-- dropped. (Exported for unit testing small budgets directly.)
pushEditHistWithin :: Int -> Int -> Int -> EditStep -> EditHist -> (EditHist, Bool)
pushEditHistWithin maxSteps maxSnaps maxBytes st (EditHist s0 sn0 by0) =
  let !s1  = st Seq.<| s0
      !sn1 = sn0 + stepSnaps st
      !by1 = by0 + stepBytes st
      trim !dropped !s !sn !by
        | Seq.null s = (EditHist Seq.empty 0 0, dropped)
        | Seq.length s == 1 && maxSteps >= 1 = (EditHist s sn by, dropped)
        | Seq.length s > maxSteps || sn > maxSnaps || by > maxBytes =
            case Seq.viewr s of
              rest Seq.:> oldest ->
                trim True rest (sn - stepSnaps oldest) (by - stepBytes oldest)
              Seq.EmptyR -> (EditHist Seq.empty 0 0, dropped)
        | otherwise = (EditHist s sn by, dropped)
  in trim False s1 sn1 by1

pushEditHist :: EditStep -> EditHist -> (EditHist, Bool)
pushEditHist = pushEditHistWithin maxEditSteps maxCropSnaps maxRetouchBytes

-- | Result of undoing or redoing one step.
data UndoOutcome = UndoOutcome
  { uoDoc   :: !AnnoDoc
  , uoBase  :: !(Maybe BaseImg)
  , uoLabel :: !StepLabel
  } deriving (Show)

-- | Pixel work required by an undo/redo step that exceeds the inline threshold
-- and should run on a background worker job ('EffUndoStep').
data UndoWork
  = UWApplyPatch ![Patch] !(Maybe ([(Image, Int)], Int))
  | UWApplyTurn  !Turn  !(Maybe ([(Image, Int)], Int))
  deriving (Show)

-- | Maximum decoded pixel count for inline 'applyPatch' during undo/redo.
-- Larger pictures route through a cancellable background job so thawing a
-- 28 MP base never blocks the event loop.
retouchSyncPixelsMax :: Int
retouchSyncPixelsMax = 1000000

-- | A picture's edits: per document, carried in its 'ImageDoc'.
data AnnoDoc = AnnoDoc
  { adOn             :: !Bool          -- ^ Image edit mode is showing for this picture.
  , adSelected       :: !(Maybe (Int,(Int,Int,Int,Int)))
  , adItems          :: !(Seq Anno)    -- ^ Painted in order over the base, first at the bottom.
  , adUndo           :: !EditHist      -- ^ Applied edits, most recent first.
  , adRedo           :: !EditHist      -- ^ Undone edits, most recent first.
  , adSaved          :: !(Int, Seq Int)
    -- ^ 'savedKey' when the picture was last written: the state id and the
    -- committed annotations' ids.
  , adStateId        :: !Int           -- ^ Monotonic state id (0: freshly decoded picture).
  , adNextId         :: !Int           -- ^ Next unique annotation / state id (never reused).
  , adCaretHidden    :: !Bool          -- ^ Blink phase only. Never part of the committed drawing.
  , adGen            :: !Int           -- ^ Bumped by every visible change (the overlay's key).
  , adDraft          :: !(Maybe Draft)
  , adWritten        :: !Bool
    -- ^ The document's file now holds a picture this session wrote: Ctrl+S
    -- no longer asks before replacing it, and nothing may re-read the file.
  , adBaseTouched    :: !Bool
    -- ^ A pixel-modifying edit (crop, retouch, turn or resize) was applied
    -- this session (even if undone since): the base is the session's own and
    -- is never re-read, refined or parked.
  , adHistoryTrimmed :: !Bool
    -- ^ At least one oldest step was evicted from 'adUndo' to stay within
    -- memory budgets.
  , adCrop           :: !(Maybe CropDraft)
    -- ^ The crop frame being set (Crop, @x@): not an edit until applied.
  , adSrc            :: !(Maybe RetouchSrc)
    -- ^ Sampled source for Clone and Heal (aligned across strokes).
  , adPickSrc        :: !Bool
    -- ^ One-shot pick-source mode (@g@): next left-click sets 'adSrc'.
  , adHover          :: !(Maybe Pt)
    -- ^ Hovered picture point (full-resolution source pixels) for brush
    -- preview while idle over the picture; 'Nothing' elsewhere.
  , adHoverGen       :: !Int
    -- ^ Bumped on hover position or hover-brush appearance changes (separate
    -- from 'adGen' so hover motion never re-rasterises committed annotations
    -- or re-sends the picture).
  } deriving (Show)

emptyAnnoDoc :: AnnoDoc
emptyAnnoDoc = AnnoDoc
  { adOn = False
  , adSelected = Nothing
  , adItems = Seq.empty
  , adUndo = emptyEditHist
  , adRedo = emptyEditHist
  , adSaved = (0, Seq.empty)
  , adStateId = 0
  , adNextId = 1
  , adCaretHidden = False
  , adGen = 0
  , adDraft = Nothing
  , adWritten = False
  , adBaseTouched = False
  , adHistoryTrimmed = False
  , adCrop = Nothing
  , adSrc = Nothing
  , adPickSrc = False
  , adHover = Nothing
  , adHoverGen = 0
  }

-- | What a write records as the saved point: the history state id and the
-- committed annotations' ids.
savedKey :: AnnoDoc -> (Int, Seq Int)
savedKey ad = (adStateId ad, fmap anId (adItems ad))

-- | Unsaved changes: what the modified flag shows. A crop frame that would
-- change the picture counts (Close and Exit ask about it; Save applies it
-- first), as an iPhone's crop does.
annoDirty :: AnnoDoc -> Bool
annoDirty ad = savedKey ad /= adSaved ad || maybe False cropPending (adCrop ad)

-- | Has the picture been edited from its initial decoded state?
annoEdited :: AnnoDoc -> Bool
annoEdited ad = adStateId ad /= 0 || not (Seq.null (adItems ad))

-- | Must the base pixels stay exactly as decoded at their current scale?
annoPinned :: AnnoDoc -> Bool
annoPinned ad = adOn ad || annoBaseFixed ad || not (Seq.null (adItems ad))
  || not (Seq.null (ehSteps (adUndo ad))) || not (Seq.null (ehSteps (adRedo ad)))

-- | The base can never come from the file again: this session wrote the
-- file, or modified the base pixels (crop, retouch, turn, resize).
annoBaseFixed :: AnnoDoc -> Bool
annoBaseFixed ad = adWritten ad || adBaseTouched ad

-- | Is anything to be drawn over the picture?
annoVisible :: AnnoDoc -> Bool
annoVisible ad = not (Seq.null (adItems ad)) || hasDraftLayer ad

-- Moving or restyling an interior item changes neither length nor tail id.
-- History state ids are unique across branches and stable during drafts.
annoItemsKey :: AnnoDoc -> (Int, Int)
annoItemsKey ad = (maybe (Seq.length (adItems ad)) (\i -> -1-i) (editingIndex ad), adStateId ad)

-- Negative keys distinguish the hidden slot without invalidating the base
-- for every keystroke. The original stays intact until a single StepChange.
editingIndex :: AnnoDoc -> Maybe Int
editingIndex ad = case adDraft ad of
  Just DText { drOriginal = Just (i,_,_) } -> Just i
  _ -> Nothing

displayItems :: AnnoDoc -> Seq Anno
displayItems ad = case editingIndex ad of
  Just i -> Seq.deleteAt i (adItems ad)
  Nothing -> adItems ad

-- | Most annotations one picture may hold (each is drawn on every frame
-- that shows it).
maxAnnotations :: Int
maxAnnotations = 2000

-- | Points one freehand stroke may collect.
maxPenPoints :: Int
maxPenPoints = 20000

-- | Characters one text annotation may hold.
maxTextChars :: Int
maxTextChars = 2000

annoTouch :: AnnoDoc -> AnnoDoc
annoTouch ad = ad { adGen = adGen ad + 1, adCaretHidden = False }

annoTouchHover :: AnnoDoc -> AnnoDoc
annoTouchHover ad = ad { adHoverGen = adHoverGen ad + 1 }

canUndo :: AnnoDoc -> Bool
canUndo = not . Seq.null . ehSteps . adUndo

canRedo :: AnnoDoc -> Bool
canRedo = not . Seq.null . ehSteps . adRedo

nextUndoLabel :: AnnoDoc -> Maybe Text
nextUndoLabel ad = case Seq.viewl (ehSteps (adUndo ad)) of
  st Seq.:< _ -> Just (stepLabelText (esLabel st))
  Seq.EmptyL  -> Nothing

nextRedoLabel :: AnnoDoc -> Maybe Text
nextRedoLabel ad = case Seq.viewl (ehSteps (adRedo ad)) of
  st Seq.:< _ -> Just (stepLabelText (esLabel st))
  Seq.EmptyL  -> Nothing

-- Internal helper: push a new step onto 'adUndo', clearing 'adRedo', also
-- returning whether any older step was evicted.
recordStepFlag :: StepLabel -> StepKind -> AnnoDoc -> (AnnoDoc, Bool)
recordStepFlag lbl kind ad =
  let !s0 = adStateId ad
      !s1 = adNextId ad
      !st = EditStep s0 s1 lbl kind
      !(u', dropped) = pushEditHist st (adUndo ad)
  in ( annoTouch ad
         { adSelected = Nothing
         , adUndo = u'
         , adRedo = emptyEditHist
         , adStateId = s1
         , adNextId = s1 + 1
         , adHistoryTrimmed = adHistoryTrimmed ad || dropped
         , adDraft = Nothing
         }
     , dropped )

recordStep :: StepLabel -> StepKind -> AnnoDoc -> AnnoDoc
recordStep lbl kind ad = fst (recordStepFlag lbl kind ad)

-- | Add an annotation (it clears the redo stack). 'Nothing' at the cap.
annoCommit :: Shape -> Rgb -> Double -> AnnoDoc -> Maybe AnnoDoc
annoCommit sh col w ad
  | Seq.length (adItems ad) >= maxAnnotations = Nothing
  | otherwise =
      let !aid = adNextId ad
          !a = Anno aid sh col w
          !st = EditStep (adStateId ad) aid (LblAnno (shapeTool sh)) (StepAnno a)
          !(u', dropped) = pushEditHist st (adUndo ad)
      in Just (annoTouch ad
                 { adSelected = Nothing
                 , adItems = adItems ad Seq.|> a
                 , adUndo = u'
                 , adRedo = emptyEditHist
                 , adStateId = aid
                 , adNextId = aid + 1
                 , adHistoryTrimmed = adHistoryTrimmed ad || dropped
                 , adDraft = Nothing
                 })

-- The index and cached bounds are valid only until the next history change.
-- Test the actual painted pixels, topmost first, so an empty box interior
-- doesn't prevent selecting something underneath it.
selectAt :: Maybe AnnoFont -> (Int,Int) -> Double -> Pt -> AnnoDoc -> AnnoDoc
selectAt mf (w,h) scale (Pt x y) ad = annoTouch ad { adSelected = findHit (Seq.length (adItems ad)-1) }
  where
    tol = max 1 (min 16 (ceiling (3 / max 0.01 scale)))
    probe = (floor x - tol, floor y - tol, 2*tol+1, 2*tol+1)
    findHit i = case Seq.lookup i (adItems ad) of
      Nothing -> Nothing
      Just a
        | Just box <- annoDeviceBox mf identityA w h a
        , Just r <- interBox probe box
        , either (const False) id (cmdsPaintInRect identityA (annoCmds mf a) r) -> Just (i,box)
        | otherwise -> findHit (i-1)

-- Keep a delta at the original z-order, not a full annotation snapshot.
changeSelected :: Maybe AnnoFont -> (Int,Int) -> Tool -> (Anno -> Maybe Anno) -> AnnoDoc -> AnnoDoc
changeSelected mf dims tool f ad = case adSelected ad of
  Just (i,_) -> changeAt mf dims tool i f ad
  Nothing -> annoTouch ad { adDraft = Nothing }

changeAt :: Maybe AnnoFont -> (Int,Int) -> Tool -> Int -> (Anno -> Maybe Anno) -> AnnoDoc -> AnnoDoc
changeAt mf (w,h) tool i f ad = case Seq.lookup i (adItems ad) of
  Just old ->
    let !new = f old
        !box = new >>= annoDeviceBox mf identityA w h
        items = case new of
          Nothing -> Seq.deleteAt i (adItems ad)
          Just a -> Seq.adjust' (const a) i (adItems ad)
    in if new == Just old || (isJust new && isNothing box)
         then annoTouch ad { adDraft = Nothing }
         else (recordStep (LblAnno tool) (StepChange i old new) ad)
                { adItems = items, adSelected = fmap (i,) box }
  _ -> annoTouch ad { adDraft = Nothing }

-- Moving/resizing can leave a fractional font size outside the size ladder.
draftTextWidth :: AnnoPrefs -> Draft -> Double
draftTextWidth p DText { drOriginal = Just (_,n,w) } | n == apSize p = w
draftTextWidth p _ = toolWidth p TText

replaceText :: Maybe AnnoFont -> (Int,Int) -> AnnoPrefs -> Draft -> AnnoDoc -> AnnoDoc
replaceText mf dims p d@DText{drOriginal=Just (i,_,_)} ad =
  let replace old = (\sh -> old { anShape = sh, anColor = apColor p, anWidth = draftTextWidth p d }) <$> finishDrag p d
  in (changeAt mf dims TText i replace ad) { adSelected = Nothing }
replaceText _ _ _ _ ad = ad

-- Force transformed paths once so repeated moves cannot retain lazy maps.
moveAnno :: Pt -> Anno -> Anno
moveAnno delta = transformAnno (ptAdd delta)

resizeAnno :: Bool -> (Int,Int,Int,Int) -> Anno -> Anno
resizeAnno grow (x,y,w,h) a =
  let center = Pt (fromIntegral x + fromIntegral w/2) (fromIntegral y + fromIntegral h/2)
      factor = if grow then 1.1 else 1/1.1
      width = anWidth a * factor
      shift p = ptAdd center (ptScale factor (ptSub p center))
  in if width < 0.5 || width > 4096 then a
     else transformAnno shift a { anWidth = width }

transformAnno :: (Pt -> Pt) -> Anno -> Anno
transformAnno shift a =
  let points ps = let qs = map shift ps in foldl' (\() q -> q `seq` ()) () qs `seq` qs
  in a { anShape = case anShape a of
       SPen ps -> SPen (points ps)
       SMarker ps -> SMarker (points ps)
       SLine p q -> SLine (shift p) (shift q)
       SArrow p q -> SArrow (shift p) (shift q)
       SRect p q fill -> SRect (shift p) (shift q) fill
       SEllipse p q fill -> SEllipse (shift p) (shift q) fill
       SText p txt st -> SText (shift p) txt st
       SCounter p n -> SCounter (shift p) n }

-- Two contrasting strokes remain legible on light and dark photographs.
selectionCmds :: Double -> AnnoDoc -> [Cmd]
selectionCmds scale ad
  | not (adOn ad) || isJust (adCrop ad) = []
  | Just DDrag{drTool=t,drFrom=a,drTo=b} <- adDraft ad, t == TBlur || t == TPixelate = outline a b
  | Just (_, (x,y,w,h)) <- adSelected ad =
      let delta = case adDraft ad of
            Just DDrag{drTool=TMove,drFrom=a,drTo=b} -> ptSub b a
            _ -> Pt 0 0
      in outline (ptAdd delta (Pt (fromIntegral x) (fromIntegral y)))
                 (ptAdd delta (Pt (fromIntegral (x+w)) (fromIntegral (y+h))))
  | otherwise = []
  where
    outline a b = concat [annoCmds Nothing (Anno (-1) (SRect a b False) c (n / max 0.001 scale))
                         | (c,n) <- [(Rgb 12 22 40,3),(Rgb 118 214 255,1.5)]]

-- | Take the baked annotations (each with its index before the stroke,
-- ascending) out of @items@, verifying each id defensively.
removeBaked :: Seq (Int, Anno) -> Seq Anno -> Either String (Seq Anno)
removeBaked baked items0 = go items0 (reverse (toList baked))
  where
    go !items [] = Right items
    go !items ((i, a) : rest) = case Seq.lookup i items of
      Just b | anId b == anId a -> go (Seq.deleteAt i items) rest
      _ -> Left "retouch history out of sync with annotations"

-- | Put baked annotations back at their indices (the inverse of 'removeBaked').
restoreBaked :: Seq (Int, Anno) -> Seq Anno -> Seq Anno
restoreBaked baked items0 = foldl' (\items (i, a) -> Seq.insertAt i a items) items0 (toList baked)

-- | Record a retouch stroke that may have baked annotations @baked@ (with
-- their indices in 'adItems') into the base, optionally preserving original
-- animation frames when this edit froze a multi-frame GIF. Verifies @baked@
-- against 'adItems' defensively, removes them, and returns whether older undo
-- steps were dropped.
retouchCommittedBakedFlag :: StepLabel -> [Patch] -> [Patch] -> Seq (Int, Anno) -> Maybe ([(Image, Int)], Int)
                          -> AnnoDoc -> Either String (AnnoDoc, Bool)
retouchCommittedBakedFlag lbl beforeP afterP baked mFrames ad = do
  !items' <- removeBaked baked (adItems ad)
  let !(ad1, dropped) = recordStepFlag lbl (StepRetouch beforeP afterP baked mFrames) ad
  Right (ad1 { adItems = items', adBaseTouched = True }, dropped)

-- | Record a retouch stroke with no baked annotations (backwards-compatible).
retouchCommittedFlag :: StepLabel -> Patch -> Patch -> Maybe ([(Image, Int)], Int)
                     -> AnnoDoc -> (AnnoDoc, Bool)
retouchCommittedFlag lbl beforeP afterP mFrames ad =
  let !(ad1, dropped) = recordStepFlag lbl (StepRetouch [beforeP] [afterP] Seq.empty mFrames) ad
  in (ad1 { adBaseTouched = True }, dropped)

-- | Record a retouch stroke on a still image with no baked annotations.
retouchCommitted :: StepLabel -> Patch -> Patch -> AnnoDoc -> AnnoDoc
retouchCommitted lbl beforeP afterP ad =
  fst (retouchCommittedFlag lbl beforeP afterP Nothing ad)

-- | Record a destructive base change (crop, resize, or flattened turn):
-- @old@ (the base before it, with the annotations then) becomes a snapshot,
-- annotations start empty on the new base, and any retouch source or crop
-- frame is cleared.
baseCommitted :: StepLabel -> BaseImg -> AnnoDoc -> AnnoDoc
baseCommitted lbl old ad =
  (recordStep lbl (StepBase old (adItems ad)) ad)
    { adItems = Seq.empty
    , adBaseTouched = True
    , adCrop = Nothing
    , adSrc = Nothing
    , adPickSrc = False
    , adHover = Nothing
    }

cropCommitted :: BaseImg -> AnnoDoc -> AnnoDoc
cropCommitted = baseCommitted LblCrop

resizeCommitted :: BaseImg -> AnnoDoc -> AnnoDoc
resizeCommitted = baseCommitted LblResize

-- | Record a whole-picture turn/flip, optionally preserving original GIF
-- frames on a lossless 'StepTurn' so undo restores the animation.
turnCommittedFrames :: Turn -> Maybe BaseImg -> Maybe ([(Image, Int)], Int) -> AnnoDoc -> AnnoDoc
turnCommittedFrames t Nothing mFrames ad =
  (recordStep (LblTurn t) (StepTurn t mFrames) ad)
    { adBaseTouched = True
    , adCrop = Nothing
    , adSrc = Nothing
    , adPickSrc = False
    , adHover = Nothing
    }
turnCommittedFrames t (Just oldBase) _ ad = baseCommitted (LblTurn t) oldBase ad

-- | Record a whole-picture turn/flip on a still image (or with a snapshot).
turnCommitted :: Turn -> Maybe BaseImg -> AnnoDoc -> AnnoDoc
turnCommitted t mOld = turnCommittedFrames t mOld Nothing

-- | Apply a 'Patch' to a 'BaseImg', collapsing animated frames to a single
-- still frame unless original frames are being restored on undo.
applyPatchToBaseWith :: [Patch] -> Maybe ([(Image, Int)], Int) -> BaseImg -> Either String BaseImg
applyPatchToBaseWith ps mFrames b = do
  !img' <- applyPatches ps (biImage b)
  let !(fs, fi) = fromMaybe ([(img', 0)], 0) mFrames
  Right $! b { biImage = img', biFrames = fs, biFrame = fi }

applyPatchToBase :: Patch -> BaseImg -> Either String BaseImg
applyPatchToBase p = applyPatchToBaseWith [p] Nothing

-- | Apply an exact 'Turn' to a 'BaseImg', swapping 'biFull' for 90° turns,
-- restoring original GIF frames when provided on undo.
applyTurnToBaseWith :: Turn -> Maybe ([(Image, Int)], Int) -> BaseImg -> Either String BaseImg
applyTurnToBaseWith t mFrames b = do
  !img' <- applyTurn t (biImage b)
  let !(fw, fh) = biFull b
      !full' = case t of
        TurnCW  -> (fh, fw)
        TurnCCW -> (fh, fw)
        _       -> (fw, fh)
      !(fs, fi) = fromMaybe ([(img', 0)], 0) mFrames
  Right $! b { biImage = img', biFrames = fs, biFrame = fi, biFull = full' }

applyTurnToBase :: Turn -> BaseImg -> Either String BaseImg
applyTurnToBase t = applyTurnToBaseWith t Nothing

-- | Take back the last annotation when the top undo step is a vector
-- annotation ('Nothing' otherwise; see 'editUndo' for full linear history).
annoUndo :: AnnoDoc -> Maybe AnnoDoc
annoUndo ad = case Seq.viewl (ehSteps (adUndo ad)) of
  st@(EditStep s0 _ _ (StepAnno _)) Seq.:< older -> case Seq.viewr (adItems ad) of
    rest Seq.:> _ ->
      let !(r', _) = pushEditHist st (adRedo ad)
          !u' = EditHist older (ehSnaps (adUndo ad)) (ehBytes (adUndo ad))
      in Just (annoTouch ad { adItems = rest, adUndo = u', adRedo = r'
                            , adStateId = s0, adDraft = Nothing })
    Seq.EmptyR -> Nothing
  _ -> Nothing

-- | Put back the last undone annotation when the top redo step is one
-- ('Nothing' otherwise; see 'editRedo').
annoRedo :: AnnoDoc -> Maybe AnnoDoc
annoRedo ad = case Seq.viewl (ehSteps (adRedo ad)) of
  st@(EditStep _ s1 _ (StepAnno a)) Seq.:< newer
    | Seq.length (adItems ad) < maxAnnotations ->
        let !(u', dropped) = pushEditHist st (adUndo ad)
            !r' = EditHist newer (ehSnaps (adRedo ad)) (ehBytes (adRedo ad))
        in Just (annoTouch ad { adItems = adItems ad Seq.|> a, adUndo = u', adRedo = r'
                              , adStateId = s1, adHistoryTrimmed = adHistoryTrimmed ad || dropped
                              , adDraft = Nothing })
  _ -> Nothing

-- | Undo the most recent step in the linear edit history.
editUndo :: BaseImg -> AnnoDoc -> Maybe (Either String UndoOutcome)
editUndo cur ad = case Seq.viewl (ehSteps (adUndo ad)) of
  Seq.EmptyL -> Nothing
  st@(EditStep s0 _ lbl kind) Seq.:< older ->
    let !u' = EditHist older (ehSnaps (adUndo ad) - stepSnaps st) (ehBytes (adUndo ad) - stepBytes st)
        finish mBase items' redoStep clearSrc =
          let !(r', _) = pushEditHist redoStep (adRedo ad)
              !ad' = annoTouch ad
                       { adSelected = Nothing
                       , adItems = items'
                       , adUndo = u'
                       , adRedo = r'
                       , adStateId = s0
                       , adDraft = Nothing
                       , adCrop = Nothing
                       , adSrc = if clearSrc then Nothing else adSrc ad
                       , adPickSrc = False
                       , adHover = if clearSrc then Nothing else adHover ad
                       }
          in Right (UndoOutcome ad' mBase lbl)
    in Just $ case kind of
         StepChange i old new ->
           let items = case new of
                 Nothing -> Seq.insertAt i old (adItems ad)
                 Just _ -> Seq.adjust' (const old) i (adItems ad)
           in finish Nothing items st False
         StepAnno _ -> case Seq.viewr (adItems ad) of
           rest Seq.:> _ -> finish Nothing rest st False
           Seq.EmptyR    -> Left "annotation history out of sync"
         StepRetouch beforeP _ baked mFrames -> do
           !b' <- applyPatchToBaseWith beforeP mFrames cur
           finish (Just b') (restoreBaked baked (adItems ad)) st False
         StepBase oldBase oldItems ->
           let !redoStep = st { esKind = StepBase cur (adItems ad) }
           in finish (Just oldBase) oldItems redoStep True
         StepTurn t mFrames -> do
           !b' <- applyTurnToBaseWith (inverseTurn t) mFrames cur
           finish (Just b') (adItems ad) st True

-- | Redo the most recent undone step in the linear edit history.
editRedo :: BaseImg -> AnnoDoc -> Maybe (Either String UndoOutcome)
editRedo cur ad = case Seq.viewl (ehSteps (adRedo ad)) of
  Seq.EmptyL -> Nothing
  st@(EditStep _ s1 lbl kind) Seq.:< newer ->
    let !r' = EditHist newer (ehSnaps (adRedo ad) - stepSnaps st) (ehBytes (adRedo ad) - stepBytes st)
        finish mBase items' undoStep clearSrc =
          let !(u', dropped) = pushEditHist undoStep (adUndo ad)
              !ad' = annoTouch ad
                       { adSelected = Nothing
                       , adItems = items'
                       , adUndo = u'
                       , adRedo = r'
                       , adStateId = s1
                       , adHistoryTrimmed = adHistoryTrimmed ad || dropped
                       , adDraft = Nothing
                       , adCrop = Nothing
                       , adSrc = if clearSrc then Nothing else adSrc ad
                       , adPickSrc = False
                       , adHover = if clearSrc then Nothing else adHover ad
                       }
          in Right (UndoOutcome ad' mBase lbl)
    in Just $ case kind of
         StepChange i _ new ->
           let items = case new of
                 Nothing -> Seq.deleteAt i (adItems ad)
                 Just a -> Seq.adjust' (const a) i (adItems ad)
           in finish Nothing items st False
         StepAnno a
           | Seq.length (adItems ad) >= maxAnnotations ->
               Left ("A picture holds at most " ++ show maxAnnotations ++ " annotations")
           | otherwise -> finish Nothing (adItems ad Seq.|> a) st False
         StepRetouch _ afterP baked _ -> do
           !items' <- removeBaked baked (adItems ad)
           !b' <- applyPatchToBaseWith afterP Nothing cur
           finish (Just b') items' st False
         StepBase newBase newItems ->
           let !undoStep = st { esKind = StepBase cur (adItems ad) }
           in finish (Just newBase) newItems undoStep True
         StepTurn t _ -> do
           !b' <- applyTurnToBase t cur
           finish (Just b') (adItems ad) st True

-- | Does undoing the top step require heavy pixel work that should run on a
-- background job rather than inline on the event loop?
editUndoNeedsJob :: BaseImg -> AnnoDoc -> Maybe (StepLabel, UndoWork)
editUndoNeedsJob cur ad = case Seq.viewl (ehSteps (adUndo ad)) of
  EditStep _ _ lbl kind Seq.:< _ ->
    let !(iw, ih) = (imgW (biImage cur), imgH (biImage cur))
    in case kind of
         StepTurn t mFrames
           | transformCost (iw, ih) (OpTurn (inverseTurn t)) > transformSyncCostMax ->
               Just (lbl, UWApplyTurn (inverseTurn t) mFrames)
         StepRetouch beforeP _ _ mFrames
           | iw * ih > retouchSyncPixelsMax ->
               Just (lbl, UWApplyPatch beforeP mFrames)
         _ -> Nothing
  Seq.EmptyL -> Nothing

-- | Does redoing the top step require heavy pixel work that should run on a
-- background job rather than inline on the event loop?
editRedoNeedsJob :: BaseImg -> AnnoDoc -> Maybe (StepLabel, UndoWork)
editRedoNeedsJob cur ad = case Seq.viewl (ehSteps (adRedo ad)) of
  EditStep _ _ lbl kind Seq.:< _ ->
    let !(iw, ih) = (imgW (biImage cur), imgH (biImage cur))
    in case kind of
         StepTurn t _
           | transformCost (iw, ih) (OpTurn t) > transformSyncCostMax ->
               Just (lbl, UWApplyTurn t Nothing)
         StepRetouch _ afterP baked _
           | iw * ih > retouchSyncPixelsMax
           , Right _ <- removeBaked baked (adItems ad) ->
               Just (lbl, UWApplyPatch afterP Nothing)
         _ -> Nothing
  Seq.EmptyL -> Nothing

-- | Finish an async undo (@isUndo = True@) or redo (@isUndo = False@) using a
-- 'BaseImg' already computed on a background job.
finishUndoWithBase :: Bool -> BaseImg -> AnnoDoc -> Maybe (Either String UndoOutcome)
finishUndoWithBase True newBase ad = case Seq.viewl (ehSteps (adUndo ad)) of
  st@(EditStep s0 _ lbl kind) Seq.:< older ->
    let !u' = EditHist older (ehSnaps (adUndo ad) - stepSnaps st) (ehBytes (adUndo ad) - stepBytes st)
        !(r', _) = pushEditHist st (adRedo ad)
        !clearSrc = case kind of { StepTurn {} -> True; _ -> False }
        !items' = case kind of
          StepRetouch _ _ baked _ -> restoreBaked baked (adItems ad)
          _                       -> adItems ad
        !ad' = annoTouch ad
                 { adSelected = Nothing
                 , adItems = items'
                 , adUndo = u'
                 , adRedo = r'
                 , adStateId = s0
                 , adDraft = Nothing
                 , adCrop = Nothing
                 , adSrc = if clearSrc then Nothing else adSrc ad
                 , adPickSrc = False
                 , adHover = if clearSrc then Nothing else adHover ad
                 }
    in Just (Right (UndoOutcome ad' (Just newBase) lbl))
  Seq.EmptyL -> Nothing
finishUndoWithBase False newBase ad = case Seq.viewl (ehSteps (adRedo ad)) of
  st@(EditStep _ s1 lbl kind) Seq.:< newer ->
    let eItems' = case kind of
          StepRetouch _ _ baked _ -> removeBaked baked (adItems ad)
          _                       -> Right (adItems ad)
    in Just $ case eItems' of
         Left err -> Left err
         Right !items' ->
           let !r' = EditHist newer (ehSnaps (adRedo ad) - stepSnaps st) (ehBytes (adRedo ad) - stepBytes st)
               !(u', dropped) = pushEditHist st (adUndo ad)
               !clearSrc = case kind of { StepTurn {} -> True; _ -> False }
               !ad' = annoTouch ad
                        { adSelected = Nothing
                       , adItems = items'
                        , adUndo = u'
                        , adRedo = r'
                        , adStateId = s1
                        , adHistoryTrimmed = adHistoryTrimmed ad || dropped
                        , adDraft = Nothing
                        , adCrop = Nothing
                        , adSrc = if clearSrc then Nothing else adSrc ad
                        , adPickSrc = False
                        , adHover = if clearSrc then Nothing else adHover ad
                        }
           in Right (UndoOutcome ad' (Just newBase) lbl)
  Seq.EmptyL -> Nothing

-- | The picture as 'savedKey' describes it was just written to the
-- document's file.
annoMarkSaved :: (Int, Seq Int) -> AnnoDoc -> AnnoDoc
annoMarkSaved k ad = ad { adSaved = k, adWritten = True }

-- | Is this annotation drawn with the text face? A message, and a badge
-- (its number). Neither is placed nor written without one: a badge would
-- otherwise show, and save, as a disc with no digits.
annoNeedsFont :: Anno -> Bool
annoNeedsFont a = case anShape a of
  SText {}    -> True
  SCounter {} -> True
  _           -> False

-- | The number the next badge shows: one past the highest still placed.
nextCounter :: AnnoDoc -> Int
nextCounter ad = 1 + maximum (0 : [ n | Anno { anShape = SCounter _ n } <- toList (adItems ad) ])

------------------------------------------------------------------------------
-- Drafts

-- | Constrain a drag's end: lines and arrows to multiples of 45°, boxes and
-- ovals to squares and circles.
constrainEnd :: Tool -> Pt -> Pt -> Pt
constrainEnd t p0@(Pt x0 y0) p1@(Pt x1 y1)
  | t == TLine || t == TArrow =
      let dx = x1 - x0; dy = y1 - y0
          len = sqrt (dx * dx + dy * dy)
          step = pi / 4
          a = fromIntegral (round (atan2 dy dx / step) :: Int) * step
      in if len <= 0 then p1 else Pt (x0 + len * cos a) (y0 + len * sin a)
  | t == TRect || t == TEllipse =
      let dx = x1 - x0; dy = y1 - y0
          s = max (abs dx) (abs dy)
          sg v = if v < 0 then -1 else 1
      in Pt (x0 + sg dx * s) (y0 + sg dy * s)
  | otherwise = const p1 p0

-- | Move a drag to a new pointer position (in source pixels). Freehand and
-- retouch tools collect points at least half a screen pixel from the last.
dragStep :: Pt -> Bool -> Draft -> Draft
dragStep p snap d = case d of
  DDrag { drTool = t } | t == TPen || t == TMarker ->
    let far = case drPts d of
          (q : _) -> ptLen (ptSub p q) * drScale d >= 0.5
          [] -> True
    in if far && drNPts d < maxPenPoints
         then d { drTo = p, drPts = p : drPts d, drNPts = drNPts d + 1, drSnap = snap }
         else d { drSnap = snap }
  DDrag {} -> d { drTo = p, drSnap = snap }
  DRetouch {} ->
    let far = case drRPts d of
          (q : _) -> ptLen (ptSub p q) * drRScale d >= 0.5
          [] -> True
        !(minX, minY, maxX, maxY) = drRBounds d
        !(Pt px py) = p
        !b' = (min minX px, min minY py, max maxX px, max maxY py)
    in if far && drRNPts d < maxStrokePoints
         then d { drRTo = p, drRPts = p : drRPts d, drRNPts = drRNPts d + 1, drRBounds = b' }
         else d { drRTo = p }
  _ -> d

-- | Advance a 'DRetouch' drag while enforcing the stroke area cap
-- ('maxHealPixels' for Heal/Spot, 'maxRetouchPixels' for Clone) against the
-- decoded image size @(iw, ih)@ and decode denominator @den0@.
-- Returns @(draft', hitCap)@; when @hitCap@ is 'True', the new point is not
-- added so releasing applies the valid stroke collected so far.
dragStepRetouch :: (Int, Int) -> Int -> Pt -> Draft -> (Draft, Bool)
dragStepRetouch imgDims den0 p@(Pt px py) d@DRetouch{} =
  let far = case drRPts d of
        (q : _) -> ptLen (ptSub p q) * drRScale d >= 0.5
        [] -> True
      !(minX, minY, maxX, maxY) = drRBounds d
      !b'@(nMinX, nMinY, nMaxX, nMaxY) = (min minX px, min minY py, max maxX px, max maxY py)
      !denD = fromIntegral (max 1 den0) :: Double
      !rImg = min maxBrushRadius (max 1.0 (drRRadius d / denD))
      !isHeal = drRTool d == THeal
      !fits = strokeBoxFits isHeal (Brush rImg retouchHardness) imgDims
                (nMinX / denD, nMinY / denD, nMaxX / denD, nMaxY / denD)
  in if not far || drRNPts d >= maxStrokePoints
       then (d { drRTo = p }, False)
       else if not fits
         then (d { drRTo = p, drRCapped = True }, True)
         else (d { drRTo = p, drRPts = p : drRPts d, drRNPts = drRNPts d + 1, drRBounds = b' }, False)
dragStepRetouch _ _ p d = (dragStep p False d, False)

-- | The shape a drag would commit now; 'Nothing' for one too small to mean
-- anything (a click with a line tool) or a retouch drag (committed via job).
finishDrag :: AnnoPrefs -> Draft -> Maybe Shape
finishDrag p d = case d of
  DDrag { drTool = t } ->
    let a = drFrom d
        b = if drSnap d then constrainEnd t a (drTo d) else drTo d
        devLen = ptLen (ptSub b a) * drScale d
        Pt ax ay = a; Pt bx by = b
        devW = abs (bx - ax) * drScale d; devH = abs (by - ay) * drScale d
    in case t of
         TPen    -> Just (SPen (reverse (drPts d)))
         TMarker -> Just (SMarker (reverse (drPts d)))
         TLine   | devLen >= 3 -> Just (SLine a b)
         TArrow  | devLen >= 3 -> Just (SArrow a b)
         TRect   | devW >= 2 && devH >= 2 -> Just (SRect a b (apFill p))
         TEllipse | devW >= 2 && devH >= 2 -> Just (SEllipse a b (apFill p))
         _ -> Nothing
  DText { drText = t } | not (T.null (T.strip t)) -> Just (SText (drAt d) t (apLetters p))
  _ -> Nothing

-- | The draft as an annotation, for drawing it while it is in progress (a
-- drag too small to commit still shows). Retouch drafts draw their own
-- overlay in 'draftCmds'.
draftAnno :: AnnoPrefs -> Draft -> Maybe Anno
draftAnno p d = case d of
  DDrag { drTool = t } ->
    let w = toolWidth p t
        b = if drSnap d then constrainEnd t (drFrom d) (drTo d) else drTo d
        sh = case t of
          TPen    -> Just (SPen (reverse (drPts d)))
          TMarker -> Just (SMarker (reverse (drPts d)))
          TLine   -> Just (SLine (drFrom d) b)
          TArrow  -> Just (SArrow (drFrom d) b)
          TRect   -> Just (SRect (drFrom d) b (apFill p))
          TEllipse -> Just (SEllipse (drFrom d) b (apFill p))
          _ -> Nothing
    in fmap (\s -> Anno (-1) s (apColor p) w) sh
  DText {} -> Just (Anno (-1) (SText (drAt d) (drText d) (apLetters p)) (apColor p) (draftTextWidth p d))
  DRetouch {} -> Nothing

------------------------------------------------------------------------------
-- The crop frame being set

-- | Crop (@x@) in progress: the frame the user set, turned by its own
-- 'frDeci'. What shows, and what Apply cuts, is 'cropEffective': that frame
-- at that angle shrunk about its centre to fit the picture, so turning it
-- back undoes the shrink. A drag sets the frame to what it shows.
data CropDraft = CropDraft
  { cdImg      :: !(Int, Int)   -- ^ The picture's size (source pixels) it is set on.
  , cdFrame    :: !Frame        -- ^ As the user set it.
  , cdFresh    :: !Bool
    -- ^ Still the whole picture it began as: a drag inside it draws a new
    -- frame (there is nothing to move), its edges and corners still resize.
  , cdRotating :: !Bool         -- ^ The last change was a turn: the fine grid shows.
  , cdDrag     :: !(Maybe CropDrag)
  } deriving (Show)

-- | A drag on the frame (the button is down).
data CropDrag = CropDrag
  { cgHandle :: !(Maybe Handle)  -- ^ What the press took hold of; 'Nothing': a new frame.
  , cgFrom   :: !Pt
    -- ^ The press, in source pixels. (A turn pressed at the frame's centre,
    -- where no angle can be read, counts from where the pointer first leaves it.)
  , cgStart  :: !Frame           -- ^ The frame showing at the press (a turn's pivot is its centre).
  , cgPrev   :: !Frame
    -- ^ 'cdFrame' at the press (a click that draws nothing restores it; a
    -- turn sets this frame's angle, as the keys do, so turning back grows it back).
  , cgFresh  :: !Bool            -- ^ 'cdFresh' at the press.
  , cgScale  :: !Double          -- ^ Terminal pixels per source pixel at the press.
  } deriving (Show)

-- | A frame on the whole picture, upright: where Crop starts, and Reset.
cropStart :: (Int, Int) -> CropDraft
cropStart dims = CropDraft dims (wholeFrame dims) True False Nothing

-- | The frame as it shows and as Apply cuts it.
cropEffective :: CropDraft -> Frame
cropEffective cd = fitFrame (cdImg cd) (cdFrame cd)

-- | Would applying it change the picture? (The whole picture, upright, is
-- a crop of nothing.)
cropPending :: CropDraft -> Bool
cropPending cd = cropEffective cd /= wholeFrame (cdImg cd)

cropDragging :: CropDraft -> Bool
cropDragging = maybe False (const True) . cdDrag

-- | Is the drag in progress turning the frame?
cropTurning :: CropDraft -> Bool
cropTurning cd = maybe False ((== Just HTurn) . cgHandle) (cdDrag cd)

-- | Turn the frame by @d@ tenths of a degree (clockwise), within the limit.
cropRotate :: Int -> CropDraft -> CropDraft
cropRotate d cd =
  let f = cdFrame cd
  in cd { cdFrame = f { frDeci = clampDeci (frDeci f + d) }, cdRotating = True }

-- | Back to the whole picture, upright.
cropReset :: CropDraft -> CropDraft
cropReset cd = (cropStart (cdImg cd)) { cdRotating = False }

-- | Grab tolerance of the frame's edges, in terminal pixels: the pointer is
-- exact with pixel reports, a cell's centre otherwise, so a cell's height
-- (more than half of it) must still reach the edge.
cropHandleTol :: (Int, Int) -> Double
cropHandleTol (cw, ch) = max 10 (0.6 * fromIntegral (max cw ch))

-- | How far out from a corner its turning band reaches ('hitTurn'), in
-- terminal pixels, for a grab tolerance @tol@ ('cropHandleTol'): the band
-- is 2.5 tolerances deep beyond the handle, at least a cell and a half
-- (the tolerance is at least 0.6 of a cell), so with cell reports some
-- cell's centre always falls in it. With 8×16 cells it reaches 35 pixels.
cropTurnReach :: Double -> Double
cropTurnReach tol = 3.5 * tol

-- Smallest frame a drag leaves, in terminal pixels.
cropMinScreen :: Double
cropMinScreen = 8

-- Around the pivot a turning drag reads no angle (it would jump about), in
-- terminal pixels.
cropTurnDead :: Double
cropTurnDead = 12

-- | What a press at @pt@ (source pixels) would take hold of, where the
-- view shows the source rectangle @shown@ (@x, y, w, h@: the zoom's crop,
-- or the whole picture) at @scale@ terminal pixels per source pixel, and a
-- handle is grabbed within @tol@ terminal pixels: @Just (Just h)@ a handle,
-- @Just Nothing@ a new frame, 'Nothing' nothing at all. In order:
--
-- * an edge or a corner within reach ('hitHandle': resize);
-- * the band just outside a corner ('hitTurn', out to 'cropTurnReach'):
--   turn the frame, as in Photoshop or Lightroom;
-- * inside the frame: move it, or draw a new one inside a fresh frame;
-- * elsewhere on the picture: draw a new frame.
--
-- Only what is on screen can be taken: an edge or a corner within reach of
-- the picture shown (so one on its border is still caught from just
-- outside it), a corner's turning band only round a corner within that
-- reach, the frame or a new one only on the picture shown. Anywhere else
-- (the margin beside a zoomed picture, which maps to source pixels off
-- screen) does nothing.
--
-- With @turnMod@ (Alt held) a press anywhere that would take something
-- turns the frame instead: the way to turn it when no room shows outside
-- its corners (a fresh frame on a picture that fills the window, or
-- zoomed in past them). Alt already turns it with the wheel.
cropGrab :: Bool -> Double -> Double -> (Int, Int, Int, Int) -> Pt -> CropDraft -> Maybe (Maybe Handle)
cropGrab turnMod tol scale (vx, vy, vw, vh) pt cd
  | turnMod, Just _ <- plain = Just (Just HTurn)
  | otherwise = plain
  where
    eff = cropEffective cd
    sc = max 1e-6 scale
    reach = tol / sc
    within m (Pt x y) = x >= fromIntegral vx - m && x <= fromIntegral (vx + vw) + m
                        && y >= fromIntegral vy - m && y <= fromIntegral (vy + vh) + m
    onShown = within 0 pt
    cornerShown (sx, sy) =
      within reach (fromLocal eff (Pt (fromIntegral sx * frW eff / 2) (fromIntegral sy * frH eff / 2)))
    plain = case hitHandle reach eff pt of
      Just h@HSide{} | within reach pt -> Just (Just h)
      _ | Just c <- hitTurn reach (cropTurnReach tol / sc) eff pt, cornerShown c -> Just (Just HTurn)
      Just HMove | onShown -> Just (if cdFresh cd then Nothing else Just HMove)
      Nothing | onShown -> Just Nothing
      _ -> Nothing

-- | A press: take hold of what 'cropGrab' says (no Alt).
cropPress :: Double -> Double -> (Int, Int, Int, Int) -> Pt -> CropDraft -> CropDraft
cropPress = cropPressWith False

-- | A press, with Alt held or not (see 'cropGrab').
cropPressWith :: Bool -> Double -> Double -> (Int, Int, Int, Int) -> Pt -> CropDraft -> CropDraft
cropPressWith turnMod tol scale shown pt cd = case cropGrab turnMod tol scale shown pt cd of
  Nothing -> cd
  Just h -> cd { cdDrag = Just (CropDrag h pt (cropEffective cd) (cdFrame cd) (cdFresh cd) (max 1e-6 scale)) }

-- | The pointer moved with the button down.
cropDragTo :: Pt -> CropDraft -> CropDraft
cropDragTo = cropDragWith False

-- | The pointer moved with the button down, @whole@ when Ctrl or Shift is
-- held: a turn then goes in whole degrees (the other drags ignore it).
--
-- A turn sets the angle of the frame the user had set ('cgPrev'), exactly
-- as @[@ and @]@ do, so what shows is that frame shrunk to fit and turning
-- back grows it back; the fine grid shows. It reads nothing while the
-- pointer is within 'cropTurnDead' of the pivot.
cropDragWith :: Bool -> Pt -> CropDraft -> CropDraft
cropDragWith whole pt@(Pt x y) cd = case cdDrag cd of
  Nothing -> cd
  Just g | Just HTurn <- cgHandle g ->
    let s0 = cgStart g
        piv = Pt (frCx s0) (frCy s0)
        dead = cropTurnDead / cgScale g
        clear (Pt px py) = (px - frCx s0) ^ (2 :: Int) + (py - frCy s0) ^ (2 :: Int) >= dead * dead
        prev = cgPrev g
        turned
          | not (clear pt) = cd
          | not (clear (cgFrom g)) = cd { cdDrag = Just g { cgFrom = pt } }
          | otherwise =
              cd { cdFrame = prev { frDeci = turnDeci whole piv (frDeci prev) (cgFrom g) pt }, cdRotating = True }
    in turned
  Just g ->
    let dims = cdImg cd
        Pt fx fy = cgFrom g
        minSz = cropMinScreen / cgScale g
        f' = case cgHandle g of
          Nothing           -> newFrame dims (frDeci (cdFrame cd)) (cgFrom g) pt
          Just HMove        -> moveFrame dims (x - fx) (y - fy) (cgStart g)
          Just (HSide sx sy) -> resizeFrame dims minSz sx sy (cgStart g) (cgFrom g) pt
          Just HTurn        -> cdFrame cd
    in cd { cdFrame = f', cdFresh = False, cdRotating = False }

-- | The button came up at @pt@: the drag ends there.
cropRelease :: Pt -> CropDraft -> CropDraft
cropRelease = cropReleaseWith False

-- | The button came up at @pt@, Ctrl or Shift held or not.
cropReleaseWith :: Bool -> Pt -> CropDraft -> CropDraft
cropReleaseWith whole pt cd = cropEndDrag (cropDragWith whole pt cd)

-- | End a drag where it is (the release, or a settle). A new frame too
-- small to mean anything (a click) leaves the frame as it was. "Too small"
-- is 'cropMinScreen' each way, or the whole picture's extent that way when
-- the picture shows thinner than that (a 4000×20 strip): a frame across
-- the whole strip is a frame, not a click.
cropEndDrag :: CropDraft -> CropDraft
cropEndDrag cd = case cdDrag cd of
  Nothing -> cd
  Just g
    | Nothing <- cgHandle g
    , let f = cropEffective cd
          (iw, ih) = cdImg cd
          least = min cropMinScreen (fromIntegral (min iw ih) * cgScale g) - 1e-6
    , min (frW f) (frH f) * cgScale g < least ->
        cd { cdFrame = cgPrev g, cdFresh = cgFresh g, cdDrag = Nothing }
    | otherwise -> cd { cdDrag = Nothing }

-- | Arrow keys: move the frame by @(dx, dy)@ source pixels.
cropMove :: Double -> Double -> CropDraft -> CropDraft
cropMove dx dy cd =
  cd { cdFrame = moveFrame (cdImg cd) dx dy (cropEffective cd), cdFresh = False, cdRotating = False }

-- | The crop frame over the picture, in source pixels, at @scale@ terminal
-- pixels per source pixel (line widths and handle sizes are terminal
-- pixels): the picture outside it shaded, a rule-of-thirds grid inside (a
-- fine one, about every 36 terminal pixels, while it is being turned: the
-- straightening aid), the outline, and the handles (corner brackets, edge
-- bars). Each line is light over a dark one, so it reads on any picture.
cropCmds :: Double -> CropDraft -> [Cmd]
cropCmds scale cd =
  [ CFill identityA EvenOdd (PSolid (Color 0 0 0 0.5)) (rectPath 0 0 (fromIntegral iw) (fromIntegral ih) ++ poly) ]
  ++ (if null gridPath then [] else [ line 2.5 0 0.3 gridPath, line 1 1 0.6 gridPath ])
  ++ [ line 3.5 0 0.5 poly, line 1.5 1 0.95 poly ]
  ++ (if null handles then [] else [ line 6 0 0.5 handles, line 3 1 1 handles ])
  where
    f = cropEffective cd
    (iw, ih) = cdImg cd
    sc = max 1e-6 scale
    px n = n / sc
    hw = frW f / 2; hh = frH f / 2
    loc u v = fromLocal f (Pt u v)
    poly = case frameCorners f of
      (c0 : rest) | hw > 0 && hh > 0 -> MoveTo c0 : map LineTo rest ++ [ClosePath]
      _ -> []
    divs len | cdRotating cd = max 3 (min 30 (round (len * sc / 36)))
             | otherwise = 3 :: Int
    nx = divs (frW f); ny = divs (frH f)
    seg a b = [MoveTo a, LineTo b]
    gridPath
      | null poly = []
      | otherwise =
          concat ([ seg (loc u (-hh)) (loc u hh)
                  | k <- [1 .. nx - 1], let u = -hw + frW f * fromIntegral k / fromIntegral nx ]
                  ++ [ seg (loc (-hw) v) (loc hw v)
                     | k <- [1 .. ny - 1], let v = -hh + frH f * fromIntegral k / fromIntegral ny ])
    arm = min (px 18) (min hw hh * 0.8)
    handles
      | null poly = []
      | otherwise =
          concat ([ [ MoveTo (loc (sx * hw) (sy * (hh - arm))), LineTo (loc (sx * hw) (sy * hh))
                    , LineTo (loc (sx * (hw - arm)) (sy * hh)) ]
                  | sx <- [-1, 1], sy <- [-1, 1] ]
                  ++ [ seg (loc (sx * hw) (-arm / 2)) (loc (sx * hw) (arm / 2)) | sx <- [-1, 1], hh > 2 * arm ]
                  ++ [ seg (loc (-arm / 2) (sy * hh)) (loc (arm / 2) (sy * hh)) | sy <- [-1, 1], hw > 2 * arm ])
    line w g a path = CStroke identityA (StrokeStyle (px w) CapButt JoinMiter 4 [] 0 False)
                                (PSolid (Color g g g a)) path

-- | Is a layer of work in progress drawn over the picture (a drag, a
-- message being typed, a crop frame)?
hasDraftLayer :: AnnoDoc -> Bool
hasDraftLayer ad = isJust (adSelected ad) || maybe False (const True) (adDraft ad) || maybe False (const True) (adCrop ad)

-- | Should a brush footprint outline be shown at the hovered picture point?
hasHoverBrush :: AnnoPrefs -> AnnoDoc -> Bool
hasHoverBrush p ad =
  adOn ad && isNothing (adDraft ad) && isNothing (adCrop ad)
  && not (adPickSrc ad) && toolHasBrush (apTool p) && isJust (adHover ad)

-- | Like 'hasDraftLayer', also true when a hover brush footprint or a
-- stationary retouch source marker should show.
hasDraftLayerFor :: AnnoPrefs -> AnnoDoc -> Bool
hasDraftLayerFor p ad =
  hasDraftLayer ad
  || hasHoverBrush p ad
  || (adOn ad && toolIsRetouch (apTool p) && isJust (retouchSourcePin ad))

-- | Idle hover preview specification: @(Maybe (hoverPt, brushRadius), Maybe crosshairPt)@.
--
-- * For any brush tool ('toolHasBrush') while hovering over the picture (not
--   dragging, cropping, or picking a source), returns the brush footprint.
-- * For Clone/Heal with a fixed pin ('SrcPoint'), returns the pin crosshair
--   whether hovering or not.
-- * For Clone/Heal with an aligned source ('SrcAligned'), returns the source
--   crosshair at @hover + offset@ (what 'retouchOpFor' will sample next) while
--   hovering.
hoverPreviewSpec :: AnnoPrefs -> Int -> Maybe RetouchSrc -> AnnoDoc
                 -> (Maybe (Pt, Double), Maybe Pt)
hoverPreviewSpec p den msrc ad
  | not (adOn ad) || isJust (adDraft ad) || isJust (adCrop ad) = (Nothing, Nothing)
  | otherwise =
      let brush = case adHover ad of
            Just hp | not (adPickSrc ad) ->
              fmap (\r -> (hp, r)) (toolBrushRadius p (apTool p) den)
            _ -> Nothing
          cross
            | not (toolIsRetouch (apTool p)) = Nothing
            | otherwise = case msrc of
                Just (SrcPoint s) -> Just s
                Just (SrcAligned _)
                  | Just hp <- adHover ad, not (adPickSrc ad) ->
                      retouchOpFor (apTool p) msrc hp >>= \(op, _) -> sourcePointAt op hp
                _ -> Nothing
      in (brush, cross)

-- | Non-hover draft layer commands (drag in progress, typed text, crop frame,
-- or stationary retouch source pin when idle).
staticDraftLayerCmds :: Maybe AnnoFont -> AnnoPrefs -> Double -> Maybe RetouchSrc -> AnnoDoc -> [Cmd]
staticDraftLayerCmds mf p scale msrc ad =
  selectionCmds scale ad ++ maybe [] (draftBodyCmds mf p) (adDraft ad)
  ++ [ c | Nothing <- [adDraft ad], Nothing <- [adCrop ad], adOn ad, toolIsRetouch (apTool p)
         , Just (SrcPoint s) <- [msrc], c <- sourceCrosshairCmds scale s ]
  ++ maybe [] (cropCmds scale) (adCrop ad)

-- | Hover-only overlay command groups (brush circle and, for aligned
-- Clone/Heal, the moving source crosshair). Kept as separate groups so a
-- distant crosshair never merges with the brush circle into one large tile.
hoverLayerCmdGroups :: AnnoPrefs -> Int -> Double -> Maybe RetouchSrc -> AnnoDoc -> [[Cmd]]
hoverLayerCmdGroups p den scale msrc ad =
  let (mBrush, mCross) = hoverPreviewSpec p den msrc ad
      mAlignedCross = case msrc of
        Just (SrcAligned _) -> mCross
        _                   -> Nothing
  in [ brushOutlineCmds scale hp r | Just (hp, r) <- [mBrush] ]
     ++ [ sourceCrosshairCmds scale sp | Just sp <- [mAlignedCross] ]

-- | Full draft layer commands at decode denominator @den@ and effective
-- retouch source @msrc@, at @scale@ terminal pixels per source pixel.
draftLayerCmdsWith :: Maybe AnnoFont -> AnnoPrefs -> Int -> Double -> Maybe RetouchSrc -> AnnoDoc -> [Cmd]
draftLayerCmdsWith mf p den scale msrc ad =
  staticDraftLayerCmds mf p scale msrc ad
  ++ (if adCaretHidden ad then [] else textCaretCmds mf p scale ad)
  ++ concat (hoverLayerCmdGroups p den scale msrc ad)

-- | That layer's commands, at @scale@ terminal pixels per source pixel.
draftLayerCmds :: Maybe AnnoFont -> AnnoPrefs -> Double -> AnnoDoc -> [Cmd]
draftLayerCmds mf p scale ad = draftLayerCmdsWith mf p 1 scale (adSrc ad) ad

-- | Live pixel preview tiles for a Clone or Heal-from-source drag (empty for
-- Spot Healing, non-retouch drafts, or when off-screen). Runs 'clonePreview'
-- (< 1 ms) on the base image and scales only the stroke's visible bounding
-- box to display pixels, so kitty never re-sends the whole picture per motion
-- event and sixel burns only the small patch over its cached base.
retouchPreviewTiles :: Image -> Int -> (Int, Int, Int, Int) -> Int -> Int -> AnnoDoc -> [(Int, Int, Image)]
retouchPreviewTiles = retouchPreviewTilesWith Nothing

-- | Like 'retouchPreviewTiles', sampling from 'presentedImage' (base composited
-- with committed annotations using @mf@ for text/badges) so the live preview
-- copies and replaces drawings exactly as the committed retouch will.
retouchPreviewTilesWith :: Maybe AnnoFont -> Image -> Int -> (Int, Int, Int, Int) -> Int -> Int -> AnnoDoc -> [(Int, Int, Image)]
retouchPreviewTilesWith mf baseImg den0 crop boxW boxH ad = case adDraft ad of
  Just d@DRetouch{} -> case drROp d of
    OpClone off -> retouchStrokePreviewTiles presented den0 crop boxW boxH (Brush (drRRadius d) retouchHardness) (reverse (drRPts d)) off
    OpHeal  off -> retouchStrokePreviewTiles presented den0 crop boxW boxH (Brush (drRRadius d) retouchHardness) (reverse (drRPts d)) off
    OpFilter{}  -> []
    OpSpot      -> []
  _ -> []
  where
    presented = presentedImage mf baseImg den0 (adItems ad)

-- | Scale a precomputed base-resolution preview 'Patch' into a
-- display-resolution preview tile over @crop@ into a @boxW × boxH@ box.
retouchPatchPreviewTiles :: Patch -> Int -> (Int, Int, Int, Int) -> Int -> Int -> [(Int, Int, Image)]
retouchPatchPreviewTiles p@(Patch px py pw ph pBuf) den0 (cx, cy, cw, ch) boxW boxH
  | patchEmpty p || boxW <= 0 || boxH <= 0 = []
  | otherwise =
      let !den  = max 1 den0
          !denD = fromIntegral den :: Double
          !sx0  = fromIntegral px * denD
          !sy0  = fromIntegral py * denD
          !sx1  = fromIntegral (px + pw) * denD
          !sy1  = fromIntegral (py + ph) * denD
          !vx0  = max sx0 (fromIntegral cx)
          !vy0  = max sy0 (fromIntegral cy)
          !vx1  = min sx1 (fromIntegral (cx + cw))
          !vy1  = min sy1 (fromIntegral (cy + ch))
      in if vx1 <= vx0 || vy1 <= vy0
           then []
           else
             let !scX = fromIntegral boxW / fromIntegral (max 1 cw)
                 !scY = fromIntegral boxH / fromIntegral (max 1 ch)
                 !ox0 = max 0 (min boxW (floor ((vx0 - fromIntegral cx) * scX)))
                 !oy0 = max 0 (min boxH (floor ((vy0 - fromIntegral cy) * scY)))
                 !ox1 = max 0 (min boxW (ceiling ((vx1 - fromIntegral cx) * scX)))
                 !oy1 = max 0 (min boxH (ceiling ((vy1 - fromIntegral cy) * scY)))
                 !ow  = ox1 - ox0
                 !oh  = oy1 - oy0
             in if ow <= 0 || oh <= 0
                  then []
                  else
                    let !subX0 = max 0 (min (pw - 1) (floor ((fromIntegral cx + fromIntegral ox0 / scX) / denD) - px))
                        !subY0 = max 0 (min (ph - 1) (floor ((fromIntegral cy + fromIntegral oy0 / scY) / denD) - py))
                        !subX1 = max (subX0 + 1) (min pw (ceiling ((fromIntegral cx + fromIntegral ox1 / scX) / denD) - px))
                        !subY1 = max (subY0 + 1) (min ph (ceiling ((fromIntegral cy + fromIntegral oy1 / scY) / denD) - py))
                        !patchImg = Image pw ph "RGBA" pBuf
                        !bs = scaleRGBA patchImg (subX0, subY0, subX1 - subX0, subY1 - subY0) ow oh
                    in [(ox0, oy0, bsToImage ow oh bs)]

-- | Render a single completed/pending Clone or Heal-from-source stroke as a
-- display-resolution preview tile (for queued/in-flight strokes and pure tests).
retouchStrokePreviewTiles :: Image -> Int -> (Int, Int, Int, Int) -> Int -> Int
                          -> Brush -> [Pt] -> (Double, Double) -> [(Int, Int, Image)]
retouchStrokePreviewTiles baseImg den0 crop boxW boxH br pts (dx, dy) =
  let !den = max 1 den0
      !denD = fromIntegral den :: Double
      !ptsImg = [ Pt (x / denD) (y / denD) | Pt x y <- pts ]
      !rImg = min maxBrushRadius (max 1.0 (brRadius br / denD))
      !brImg = Brush rImg (brHardness br)
      !offImg = (dx / denD, dy / denD)
  in case clonePreview baseImg brImg ptsImg offImg of
       Left _  -> []
       Right p -> retouchPatchPreviewTiles p den crop boxW boxH

-- | Translucent vector overlay commands for in-flight or queued Spot Heal
-- strokes so rapid dabs stay visible while waiting for earlier jobs to land.
pendingRetouchCmds :: AnnoPrefs -> [(Brush, [Pt], RetouchOp)] -> [Cmd]
pendingRetouchCmds p = concatMap $ \(br, pts, op) -> case op of
  OpSpot -> freehand pts (solid (apColor p) 0.45) (2 * brRadius br)
  _      -> []

-- | Result of running a retouch stroke against the presented picture: the
-- new base, the drawings baked into it (each with its index in 'adItems'
-- before the stroke, ascending), and before/after patches over only the
-- pixels that changed ('changedRects'), so the undo step costs what the
-- stroke changed rather than the drawings' bounding boxes.
data RetouchApplied = RetouchApplied
  { raBefore :: ![Patch]           -- ^ Base pixels before the stroke, one patch per changed rectangle.
  , raAfter  :: ![Patch]           -- ^ The same rectangles after baking and retouching.
  , raImage  :: !Image             -- ^ Updated base image.
  , raBaked  :: !(Seq (Int, Anno)) -- ^ Drawings baked into the base, with their former indices.
  , raRects  :: ![(Int, Int, Int, Int)]
      -- ^ Where the presented picture may differ afterwards (the stroke's write
      --   box and each baked drawing's box), for callers caching it by region.
  } deriving (Show)

-- | Clipped pixel bounding box @(x0, y0, w, h)@ of raster commands under @view@
-- on a @w × h@ canvas, matching 'bandsFor' / 'renderLayers'.
cmdsDeviceBox :: Affine -> Int -> Int -> [Cmd] -> Maybe (Int, Int, Int, Int)
cmdsDeviceBox view w h cmds = case cmdsBounds view cmds of
  Nothing -> Nothing
  Just (Rect bx0 by0 bx1 by1)
    | any (\v -> isNaN v || isInfinite v) [bx0, by0, bx1, by1] -> Nothing
    | otherwise ->
        let !x0 = max 0 (min w (floor bx0))
            !x1 = max 0 (min w (ceiling bx1))
            !y0 = max 0 (min h (floor by0))
            !y1 = max 0 (min h (ceiling by1))
        in if x1 <= x0 || y1 <= y0 then Nothing else Just (x0, y0, x1 - x0, y1 - y0)

-- | Transform a source-space 'Rect' under @view@ and clip to a @w × h@ device
-- canvas, matching 'cmdsDeviceBox'.
rectDeviceBox :: Affine -> Int -> Int -> Rect -> Maybe (Int, Int, Int, Int)
rectDeviceBox view w h (Rect rx0 ry0 rx1 ry1)
  | any (\v -> isNaN v || isInfinite v) [rx0, ry0, rx1, ry1] = Nothing
  | otherwise =
      let Pt ax ay = applyA view (Pt rx0 ry0)
          Pt bx by = applyA view (Pt rx1 ry0)
          Pt cx cy = applyA view (Pt rx0 ry1)
          Pt dx dy = applyA view (Pt rx1 ry1)
          xs = [ax, bx, cx, dx]
          ys = [ay, by, cy, dy]
      in if any (\v -> isNaN v || isInfinite v) (xs ++ ys)
           then Nothing
           else
             let !x0 = max 0 (min w (floor (minimum xs)))
                 !x1 = max 0 (min w (ceiling (maximum xs)))
                 !y0 = max 0 (min h (floor (minimum ys)))
                 !y1 = max 0 (min h (ceiling (maximum ys)))
             in if x1 <= x0 || y1 <= y0 then Nothing else Just (x0, y0, x1 - x0, y1 - y0)

-- | Clipped pixel bounding box @(x0, y0, w, h)@ of one annotation on a @w × h@
-- base canvas under @view@. When the text face is not loaded (@Nothing@),
-- 'SText' and 'SCounter' use a conservative local bounding box around their
-- anchor so retouches far away still succeed while strokes overlapping (or
-- baking past) them are caught and refused.
annoDeviceBox :: Maybe AnnoFont -> Affine -> Int -> Int -> Anno -> Maybe (Int, Int, Int, Int)
annoDeviceBox mf view w h a = case (mf, anShape a) of
  (Nothing, SText (Pt x0 y0) txt st)
    | T.null txt -> Nothing
    | otherwise ->
        let !sz = if isNaN (anWidth a) || anWidth a <= 0 then 1 else anWidth a
            ls = T.splitOn "\n" txt
            !nLines = max 1 (length ls)
            !maxCols = maximum (0 : map T.length ls)
            !rx0 = x0 - (if lsAlign st == AlignLeft then 0.5 else fromIntegral maxCols * 2 + 0.5) * sz
            !ry0 = y0 - 0.5 * sz
            !rx1 = x0 + (fromIntegral maxCols * 2 + 0.5) * sz
            !ry1 = y0 + (fromIntegral nLines * 1.6 + 0.5) * sz
        in rectDeviceBox view w h (Rect rx0 ry0 rx1 ry1)
  (Nothing, SCounter (Pt cx cy) n) ->
        let !r = if isNaN (anWidth a) || anWidth a <= 0 then 1 else anWidth a
            !nDig = max 1 (length (show n))
            !rx = max (r * 1.15) (fromIntegral nDig * r * 0.75)
            !ry = r * 1.15
        in rectDeviceBox view w h (Rect (cx - rx) (cy - ry) (cx + rx) (cy + ry))
  _ -> cmdsDeviceBox view w h (annoCmds mf a)

------------------------------------------------------------------------------
-- The presented picture, region by region

-- | Side of the square tiles the presented picture is rendered in. The job
-- reading a stroke's source and the live preview build their regions from
-- the same tile grid, so both see the same pixels (the rasteriser's float
-- rounding depends a little on where a band starts).
presentedTilePx :: Int
presentedTilePx = 256

-- | The drawings' raster commands under @view@, each with its device bounds
-- computed once, for culling per tile ('presentedTile').
presentedCmds :: Maybe AnnoFont -> Affine -> [Anno] -> [(Maybe Rect, Cmd)]
presentedCmds mf view annos = [ (cmdBounds view c, c) | c <- annosCmds mf annos ]

-- | The tiles (column, row) of a @w × h@ picture that a rectangle touches.
presentedTilesFor :: (Int, Int) -> (Int, Int, Int, Int) -> [(Int, Int)]
presentedTilesFor (iw, ih) (rx, ry, rw, rh)
  | rw <= 0 || rh <= 0 || iw <= 0 || ih <= 0 = []
  | otherwise =
      let !t = presentedTilePx
          !x0 = max 0 rx `quot` t
          !y0 = max 0 ry `quot` t
          !x1 = (min iw (rx + rw) - 1) `quot` t
          !y1 = (min ih (ry + rh) - 1) `quot` t
      in [ (i, j) | j <- [y0 .. y1], i <- [x0 .. x1] ]

-- | A tile's rectangle in base pixels.
presentedTileRect :: (Int, Int) -> (Int, Int) -> (Int, Int, Int, Int)
presentedTileRect (iw, ih) (i, j) =
  let !t = presentedTilePx
      !x = i * t
      !y = j * t
  in (x, y, max 0 (min t (iw - x)), max 0 (min t (ih - y)))

-- | One tile of the presented picture: 'Nothing' when no drawing leaves any
-- alpha in it (the base's pixels are the answer, nothing is allocated).
presentedTile :: Affine -> [(Maybe Rect, Cmd)] -> Image -> (Int, Int) -> Either String (Maybe (UArray Int Word8))
presentedTile view bounded img ij =
  renderTileOverBase view bounded img (presentedTileRect (imgW img, imgH img) ij)

-- | A region of the presented picture from the base and its painted tiles
-- (each with its rectangle), as @(x0, y0, image)@ with the image anchored at
-- @(x0, y0)@: the base itself, uncopied, when no tile is painted, and the
-- tile itself when the region lies inside one painted tile.
assembleRegion :: Image -> (Int, Int, Int, Int) -> [((Int, Int, Int, Int), UArray Int Word8)] -> (Int, Int, Image)
assembleRegion base _ [] = (0, 0, base)
assembleRegion (Image _ _ fmt _) (rx, ry, rw, rh) [((tx, ty, tw, th), tBuf)]
  | rx >= tx && ry >= ty && rx + rw <= tx + tw && ry + rh <= ty + th = (tx, ty, Image tw th fmt tBuf)
assembleRegion base@(Image iw _ fmt src) (rx, ry, rw, rh) ts = (rx, ry, Image rw rh fmt arr)
  where
    arr = runST $ do
      dst <- newArray_ (0, rw * rh * 4 - 1) :: ST s (STUArray s Int Word8)
      let copyRows sBuf !sx !sy !sw !x0 !y0 !x1 !y1 =
            forM_ [y0 .. y1 - 1] $ \y -> do
              let !so = ((y - sy) * sw + (x0 - sx)) * 4
                  !doff = ((y - ry) * rw + (x0 - rx)) * 4
                  !n = (x1 - x0) * 4
                  go !k | k >= n = return ()
                        | otherwise = unsafeWrite dst (doff + k) (unsafeAt sBuf (so + k)) >> go (k + 1)
              go 0
      copyRows src 0 0 iw rx ry (rx + rw) (ry + rh)
      forM_ ts $ \((tx, ty, tw, th), tBuf) -> do
        let !x0 = max rx tx
            !y0 = max ry ty
            !x1 = min (rx + rw) (tx + tw)
            !y1 = min (ry + rh) (ty + th)
        when (x1 > x0 && y1 > y0) $ copyRows tBuf tx ty tw x0 y0 x1 y1
      unsafeFreeze dst
    _ = base

-- | A rectangle of the presented picture, rendered tile by tile
-- ('presentedTile'). 'Left' when the drawings could not be rendered whole.
presentedRegion :: Affine -> [(Maybe Rect, Cmd)] -> Image -> (Int, Int, Int, Int) -> Either String (Int, Int, Image)
presentedRegion view bounded img rect
  | null bounded = Right (0, 0, img)
  | otherwise = do
      let dims = (imgW img, imgH img)
      ts <- mapM (\ij -> fmap (\m -> (presentedTileRect dims ij, m)) (presentedTile view bounded img ij))
                 (presentedTilesFor dims rect)
      Right $! assembleRegion img rect [ (r, b) | (r, Just b) <- ts ]

-- | Base image composited with all committed annotations at base resolution
-- (@den0@), tile by tile as the retouch tools read it. The base itself, with
-- no copy, when there are no annotations (or if they cannot be rendered).
presentedImage :: Maybe AnnoFont -> Image -> Int -> Seq Anno -> Image
presentedImage mf baseImg den0 items
  | Seq.null items = baseImg
  | otherwise =
      let !denD = fromIntegral (max 1 den0) :: Double
          !view = scaleA (1 / denD) (1 / denD)
      in case presentedRegion view (presentedCmds mf view (toList items)) baseImg
                (0, 0, imgW baseImg, imgH baseImg) of
           Right (_, _, img) -> img
           Left _            -> baseImg

------------------------------------------------------------------------------
-- Retouching what is presented

-- | Pixels of overlap tests one stroke may spend rendering to decide which
-- drawings under a baked one must be baked with it
-- ('applyRetouchOnPresented'); only cells both drawings can reach are
-- rendered ('cmdsOverlapInRect'). Past it, overlapping bounding boxes count
-- as overlapping (more is baked, which is still correct).
closureProbePixels :: Int
closureProbePixels = 16 * 1000 * 1000

-- | Side of the tiles 'changedRects' compares.
changedTilePx :: Int
changedTilePx = 32

-- | The rectangles where two same-sized images differ, at 'changedTilePx'
-- granularity, looking only inside @cands@ (which must cover every change):
-- the changed tiles of each row, adjacent ones joined.
changedRects :: Image -> Image -> [(Int, Int, Int, Int)] -> [(Int, Int, Int, Int)]
changedRects (Image iw ih _ a) (Image _ _ _ b) cands =
  concatMap runs (IM.toAscList rows)
  where
    !t = changedTilePx
    !ntx = (iw + t - 1) `quot` t
    tiles = IS.fromList
      [ j * ntx + i
      | (cx, cy, cw, ch) <- cands, cw > 0, ch > 0
      , let !x0 = max 0 cx; !y0 = max 0 cy
            !x1 = min iw (cx + cw); !y1 = min ih (cy + ch)
      , x1 > x0, y1 > y0
      , j <- [y0 `quot` t .. (y1 - 1) `quot` t], i <- [x0 `quot` t .. (x1 - 1) `quot` t] ]
    changed = [ k | k <- IS.toAscList tiles, differs (k `rem` ntx) (k `quot` ntx) ]
    rows = IM.fromListWith (flip (++)) [ (k `quot` ntx, [k `rem` ntx]) | k <- changed ]
    differs !i !j =
      let !x0 = i * t; !y0 = j * t
          !x1 = min iw (x0 + t); !y1 = min ih (y0 + t)
          !n = (x1 - x0) * 4
          row !y | y >= y1 = False
                 | otherwise =
                     let !o = (y * iw + x0) * 4
                         go !k | k >= n = row (y + 1)
                               | unsafeAt a (o + k) /= unsafeAt b (o + k) = True
                               | otherwise = go (k + 1)
                     in go 0
      in row y0
    runs (j, is0) = go is0
      where
        go [] = []
        go (i : rest) = let (i1, rest') = extend i rest in rect i i1 : go rest'
        extend i (k : ks) | k == i + 1 = extend k ks
        extend i ks = (i, ks)
        rect i0 i1 =
          let !x0 = i0 * t; !y0 = j * t
          in (x0, y0, min iw ((i1 + 1) * t) - x0, min ih (y0 + t) - y0)

-- | Run a retouch stroke (brush, polyline and op in full-resolution source
-- pixels) against the presented picture @P@ (the base with every drawing,
-- at base resolution @den0@), keeping drawings vectors wherever that does
-- not change what is presented.
--
-- The stroke reads its pixels (destination, source, Spot Heal's search
-- window) from @P@, rendered only over the rectangles it reads
-- ('presentedRegion'), so cloning from a drawing copies its pixels and
-- leaves the drawing a vector. Only drawings that actually paint (any
-- alpha) inside the stroke's write box @W@ ('retouchRegions') are baked
-- into the base, plus, for z-order, every drawing under a baked one that
-- overlaps it (transitively: tested by rendering both over the cells of
-- their boxes' intersection that both can reach, up to
-- 'closureProbePixels' rendered, then by boxes). Unbaked
-- drawings stay vectors in their order. Inside @W@ the result equals
-- retouching @P@; outside it the presented picture is unchanged, up to
-- ±1-2 per channel where a baked drawing lies under an unbaked one (two
-- roundings to 8 bits instead of one).
--
-- The patches cover only the tiles that changed ('changedRects'); when
-- they reach half of a picture over 1 MP they become whole-image shares
-- (the before patch is the old base, the after patch the new one), which
-- is cheaper than copying that much.
applyRetouchOnPresented
  :: Maybe AnnoFont
  -> Image
  -> Int
  -> Seq Anno
  -> Brush
  -> [Pt]
  -> RetouchOp
  -> Either String RetouchApplied
applyRetouchOnPresented mf baseImg den0 items br0 pts0 op0 = do
  let !den  = max 1 den0
      !denD = fromIntegral den :: Double
      scPt (Pt x y) = Pt (x / denD) (y / denD)
      !scOp = case op0 of
        OpClone (dx, dy) -> OpClone (dx / denD, dy / denD)
        OpHeal  (dx, dy) -> OpHeal  (dx / denD, dy / denD)
        OpFilter pix n   -> OpFilter pix (max 1 (n `div` den))
        OpSpot           -> OpSpot
      !br  = Brush (max 1.0 (brRadius br0 / denD)) (brHardness br0)
      !pts = map scPt pts0
      !(iw, ih) = (imgW baseImg, imgH baseImg)
      !view = scaleA (1 / denD) (1 / denD)
      runPlain = do
        (b, a) <- applyRetouch baseImg br pts scOp
        if patchEmpty a
          then Right (RetouchApplied [] [] baseImg Seq.empty [])
          else do
            !img' <- applyPatch a baseImg
            Right (RetouchApplied [b] [a] img' Seq.empty [(pX a, pY a, pW a, pH a)])
  mReg <- retouchRegions (iw, ih) br pts scOp
  case mReg of
    Nothing -> runPlain
    Just (wBox, _)
      | Seq.null items -> runPlain
      | otherwise -> do
          let isHeal = case scOp of { OpClone _ -> False; _ -> True }
              ptsBbox (Pt x0 y0 : ps) = go x0 y0 x0 y0 ps
                where
                  go !mnX !mnY !mxX !mxY [] = (mnX, mnY, mxX, mxY)
                  go !mnX !mnY !mxX !mxY (Pt x y : qs) =
                    go (min mnX x) (min mnY y) (max mxX x) (max mxY y) qs
              ptsBbox [] = (0, 0, 0, 0)
          -- The stroke's own cap first (the same Left as applyRetouch).
          case scOp of
            OpFilter{} -> checkFilterBox wBox
            _ -> checkStrokeBox isHeal br (iw, ih) (ptsBbox pts)
          let itemsL = toList items
              -- each drawing's box, a pixel wider for glyph phase
              info = [ (i, a, annoDeviceBox mf view iw ih a >>= growBox 1)
                     | (i, a) <- zip [0 :: Int ..] itemsL ]
              growBox m (x, y, w, h) =
                let !x0 = max 0 (x - m); !y0 = max 0 (y - m)
                    !x1 = min iw (x + w + m); !y1 = min ih (y + h + m)
                in if x1 > x0 && y1 > y0 then Just (x0, y0, x1 - x0, y1 - y0) else Nothing
              -- text without a face: only its box is known
              boxOnly a = isNothing mf && annoNeedsFont a
              cmdsOf = annoCmds mf
              paintsInW (_, a, mb) = case mb >>= interBox wBox of
                Nothing -> False
                Just r | boxOnly a -> True
                       | otherwise -> either (const True) id (cmdsPaintInRect view (cmdsOf a) r)
              painters = IS.fromList [ i | x@(i, _, _) <- info, paintsInW x ]
              -- top down: a drawing joins when it overlaps one already baked above it
              closure !_ acc [] = acc
              closure !bud acc (x@(i, a, mb) : rest)
                | i `IS.member` painters = closure bud (x : acc) rest
                | otherwise =
                    let (hit, bud') = overlapsAny bud a mb acc
                    in closure bud' (if hit then x : acc else acc) rest
              overlapsAny !bud _ _ [] = (False, bud)
              overlapsAny !bud a ma ((_, b, mb) : ys) = case (ma, mb) of
                (Just ba, Just bb) | Just r <- interBox ba bb ->
                  if boxOnly a || boxOnly b
                    then (True, bud)
                    else case cmdsOverlapInRect view (cmdsOf a) (cmdsOf b) r (max 0 bud) of
                           Right (False, spent) -> overlapsAny (bud - spent) a ma ys
                           Right (True, spent)  -> (True, bud - spent)
                           Left _               -> (True, bud)
                _ -> overlapsAny bud a ma ys
              baked = closure closureProbePixels [] (reverse info)   -- ascending index
              bakedAs = [ a | (_, a, _) <- baked ]
          when (isNothing mf && any annoNeedsFont bakedAs) $
            Left "the text font is not loaded, so text and numbers cannot be retouched with the picture"
          let bounded = presentedCmds mf view itemsL
          !strokeAfter <- applyRetouchAfterWith (iw, ih) (presentedRegion view bounded baseImg) br pts scOp
          let mStroke = if patchEmpty strokeAfter then [] else [(pX strokeAfter, pY strokeAfter, pW strokeAfter, pH strokeAfter)]
          if null baked
            then case mStroke of
              [] -> Right (RetouchApplied [] [] baseImg Seq.empty [])
              (r@(x, y, w, h) : _) -> do
                !before <- extractPatch baseImg x y w h
                !img' <- applyPatch strokeAfter baseImg
                Right (RetouchApplied [before] [strokeAfter] img' Seq.empty [r])
            else do
              let bakeCmds = annosCmds mf bakedAs
              !bakedPix <- flattenOnto mf view iw ih (imgPix baseImg) bakedAs
              let !bakedImg = baseImg { imgPix = bakedPix }
              -- flattenOnto made a fresh unshared array when there was anything to
              -- draw, and strokeAfter is forced: write it in place, no second copy.
              !finalImg <- if null bakeCmds
                             then applyPatch strokeAfter bakedImg
                             else applyPatchInPlace strokeAfter bakedImg
              let cands = mStroke ++ [ b | (_, _, Just b) <- baked ]
                  rects = changedRects baseImg finalImg cands
                  !area = sum [ fromIntegral (w * h) :: Integer | (_, _, w, h) <- rects ]
                  !whole = fromIntegral iw * fromIntegral ih :: Integer
              (bs, as) <-
                if whole > fromIntegral retouchSyncPixelsMax && area * 2 >= whole
                  then Right ([Patch 0 0 iw ih (imgPix baseImg)], [Patch 0 0 iw ih (imgPix finalImg)])
                  else do
                    bs <- mapM (\(x, y, w, h) -> extractPatch baseImg x y w h) rects
                    as <- mapM (\(x, y, w, h) -> extractPatch finalImg x y w h) rects
                    Right (bs, as)
              Right (RetouchApplied bs as finalImg (Seq.fromList [ (i, a) | (i, a, _) <- baked ]) cands)
  where

interBox :: (Int,Int,Int,Int) -> (Int,Int,Int,Int) -> Maybe (Int,Int,Int,Int)
interBox (ax, ay, aw, ah) (bx, by, bw, bh) =
  let !x0 = max ax bx; !y0 = max ay by
      !x1 = min (ax + aw) (bx + bw); !y1 = min (ay + ah) (by + bh)
  in if x1 > x0 && y1 > y0 then Just (x0, y0, x1 - x0, y1 - y0) else Nothing

bsToImage :: Int -> Int -> BS.ByteString -> Image
bsToImage w h bs =
  let !n = w * h * 4
      !arr = runST $ do
        m <- newArray_ (0, n - 1) :: ST s (STUArray s Int Word8)
        let go !i
              | i >= n    = pure ()
              | otherwise = unsafeWrite m i (BU.unsafeIndex bs i) >> go (i + 1)
        go 0
        unsafeFreeze m
  in Image w h "RGBA" arr

------------------------------------------------------------------------------
-- Fonts

-- | The face text annotations are drawn with, and the provider's key for it
-- (which keeps glyph-cache keys unique).
data AnnoFont = AnnoFont !Int Font
              | AnnoFaces !Int Font ![((LetterFamily,Bool,Bool),(Int,Font))]

instance Show AnnoFont where
  show (AnnoFaces k _ _) = "AnnoFaces " ++ show k
  show (AnnoFont k _) = "AnnoFont " ++ show k

-- | Whether the text face has been looked for (the driver loads it on a
-- background job the first time image edit mode shows).
data FontState = FontUnknown | FontReady !AnnoFont | FontMissing
  deriving (Show)

fontOf :: FontState -> Maybe AnnoFont
fontOf (FontReady f) = Just f
fontOf _ = Nothing

------------------------------------------------------------------------------
-- Drawing: annotations as scene commands in source pixels

pen :: Double -> StrokeStyle
pen w = StrokeStyle w CapRound JoinRound 4 [] 0 False

solid :: Rgb -> Double -> Paint
solid c a = PSolid (toColor c a)

markerAlpha :: Double
markerAlpha = 0.4

annosCmds :: Maybe AnnoFont -> [Anno] -> [Cmd]
annosCmds mf = concatMap (annoCmds mf)

annoCmds :: Maybe AnnoFont -> Anno -> [Cmd]
annoCmds mf (Anno _ sh col w0) =
  let w = if isNaN w0 || w0 <= 0 then 1 else w0 in
  case sh of
    SPen pts -> freehand pts (solid col 1) w
    SMarker pts -> freehand pts (solid col markerAlpha) w
    SLine a b -> [ CStroke identityA (pen w) (solid col 1) [MoveTo a, LineTo b] ]
    SArrow a b -> arrowCmds a b col w
    SRect (Pt x0 y0) (Pt x1 y1) fill ->
      let p = rectPath (min x0 x1) (min y0 y1) (abs (x1 - x0)) (abs (y1 - y0))
      in if fill then [ CFill identityA NonZero (solid col 1) p ]
         else [ CStroke identityA (StrokeStyle w CapSquare JoinMiter 4 [] 0 False) (solid col 1) p ]
    SEllipse a b fill ->
      let p = ellipsePath a b
      in if fill then [ CFill identityA NonZero (solid col 1) p ]
         else [ CStroke identityA (pen w) (solid col 1) p ]
    SText p t st -> case mf of
      Just f -> textCmds f st w p t col
      Nothing -> []
    SCounter c n -> badgeCmds mf c n col w

-- | A drag in progress: annotations, text caret, or retouch brush outline /
-- spot-heal mask / moving source crosshair.
draftCmds :: Maybe AnnoFont -> AnnoPrefs -> Draft -> [Cmd]
draftCmds mf p d = draftBodyCmds mf p d ++ case d of
  DText{} -> caretCmds mf p d (drScale d)
  _ -> []

-- The driver places this separately from the lettering, so a phase change
-- never invalidates the draft or burns the insertion bar into the picture.
textCaretCmds :: Maybe AnnoFont -> AnnoPrefs -> Double -> AnnoDoc -> [Cmd]
textCaretCmds mf p scale ad = case adDraft ad of
  Just d@DText{} -> caretCmds mf p d scale
  _ -> []

draftBodyCmds :: Maybe AnnoFont -> AnnoPrefs -> Draft -> [Cmd]
draftBodyCmds mf p d = case d of
  DRetouch {} ->
    let !sc = drRScale d
        !spotMask = case drROp d of
          OpSpot -> freehand (reverse (drRPts d)) (solid (apColor p) 0.45) (2 * drRRadius d)
          _      -> []
        !brushOutline = brushOutlineCmds sc (drRTo d) (drRRadius d)
        !crosshair = maybe [] (sourceCrosshairCmds sc) (sourcePointAt (drROp d) (drRTo d))
    in spotMask ++ brushOutline ++ crosshair
  _ -> case draftAnno p d of
    Nothing -> []
    Just a -> annoCmds mf a

-- High-contrast circle outline at the active retouch brush position.
brushOutlineCmds :: Double -> Pt -> Double -> [Cmd]
brushOutlineCmds scale pt r =
  let !sc = max 1e-6 scale
      !path = circlePath pt r
  in [ CStroke identityA (StrokeStyle (3.0 / sc) CapButt JoinRound 4 [] 0 False) (PSolid (Color 0 0 0 0.65)) path
     , CStroke identityA (StrokeStyle (1.2 / sc) CapButt JoinRound 4 [] 0 False) (PSolid (Color 1 1 1 0.95)) path ]

-- High-contrast crosshair at the sampled or moving retouch source point.
sourceCrosshairCmds :: Double -> Pt -> [Cmd]
sourceCrosshairCmds scale (Pt sx sy) =
  let !sc = max 1e-6 scale
      !arm = 9.0 / sc
      !gap = 2.5 / sc
      !path = [ MoveTo (Pt (sx - arm) sy), LineTo (Pt (sx - gap) sy)
              , MoveTo (Pt (sx + gap) sy), LineTo (Pt (sx + arm) sy)
              , MoveTo (Pt sx (sy - arm)), LineTo (Pt sx (sy - gap))
              , MoveTo (Pt sx (sy + gap)), LineTo (Pt sx (sy + arm)) ]
      !ring = circlePath (Pt sx sy) (4.5 / sc)
  in [ CStroke identityA (StrokeStyle (3.5 / sc) CapButt JoinMiter 4 [] 0 False) (PSolid (Color 0 0 0 0.7)) (path ++ ring)
     , CStroke identityA (StrokeStyle (1.5 / sc) CapButt JoinMiter 4 [] 0 False) (PSolid (Color 1 1 1 0.98)) (path ++ ring) ]

-- | Pre-rendered brush outline sprite at display radii @(rx, ry)@ (device
-- pixels), matching 'brushOutlineCmds'. Returns @(halfX, halfY, image)@ with
-- the circle centred at @(halfX + 0.5, halfY + 0.5)@.
brushSpriteImage :: Double -> Double -> (Int, Int, Image)
brushSpriteImage rx ry =
  let !halfX = max 2 (ceiling (rx + 3.0))
      !halfY = max 2 (ceiling (ry + 3.0))
      !w = 2 * halfX + 1
      !h = 2 * halfY + 1
      !path = ovalPath (fromIntegral halfX + 0.5) (fromIntegral halfY + 0.5) rx ry
      !cmds = [ CStroke identityA (StrokeStyle 3.0 CapButt JoinRound 4 [] 0 False) (PSolid (Color 0 0 0 0.65)) path
              , CStroke identityA (StrokeStyle 1.2 CapButt JoinRound 4 [] 0 False) (PSolid (Color 1 1 1 0.95)) path ]
      !opts = defaultRenderOpts w h identityA
      !(img, _) = renderScene opts (Scene (Rect 0 0 (fromIntegral w) (fromIntegral h)) cmds [])
  in (halfX, halfY, img)

-- | Pre-rendered source crosshair sprite (27x27 device pixels), matching
-- 'sourceCrosshairCmds', centred at @(13.5, 13.5)@.
crosshairSpriteImage :: (Int, Image)
crosshairSpriteImage =
  let !half = 13
      !side = 2 * half + 1
      !cmds = sourceCrosshairCmds 1.0 (Pt (fromIntegral half + 0.5) (fromIntegral half + 0.5))
      !opts = defaultRenderOpts side side identityA
      !(img, _) = renderScene opts (Scene (Rect 0 0 (fromIntegral side) (fromIntegral side)) cmds [])
  in (half, img)

-- | Clipped kitty sprite placement @(ax, ay, srcX, srcY, srcW, srcH)@ for a
-- sprite of size @(sw, sh)@ centred at pixel @(halfX, halfY)@ placed at source
-- point @pt@ inside picture box @(x0, y0, boxW, boxH)@ showing source crop
-- origin @(cx, cy)@ at scale @(scX, scY)@.
-- Uses 'floor' on the device pixel coordinate (which sits at @pixel + 0.5@
-- from 'pointerSrc') so consecutive 1 px moves shift the sprite centre by
-- exactly 1 px with no round-half-even jitter.
clipHoverPlace :: (Int, Int, Int, Int) -> (Int, Int) -> (Double, Double)
               -> (Int, Int, Int, Int) -> Pt
               -> Maybe (Int, Int, Int, Int, Int, Int)
clipHoverPlace (x0, y0, boxW, boxH) (cx, cy) (scX, scY) (sw, sh, halfX, halfY) (Pt sx sy) =
  let !px  = floor ((sx - fromIntegral cx) * scX) :: Int
      !py  = floor ((sy - fromIntegral cy) * scY) :: Int
      !tx  = px - halfX
      !ty  = py - halfY
      !vx0 = max 0 tx
      !vy0 = max 0 ty
      !vx1 = min boxW (tx + sw)
      !vy1 = min boxH (ty + sh)
  in if vx1 > vx0 && vy1 > vy0
       then Just (x0 + vx0, y0 + vy0, vx0 - tx, vy0 - ty, vx1 - vx0, vy1 - vy0)
       else Nothing

-- A smooth freehand path through the points (quadratic curves between the
-- midpoints, the usual cure for a jittery pointer), or a dot for a click.
freehand :: [Pt] -> Paint -> Double -> [Cmd]
freehand [] _ _ = []
freehand pts@(p0 : rest) paint w
  | all (== p0) rest = [ CFill identityA NonZero paint (circlePath p0 (w / 2)) ]
  | otherwise = [ CStroke identityA (pen w) paint (MoveTo p0 : go pts) ]
  where
    go (_ : b : more@(c : _)) = QuadTo b (mid b c) : go (b : more)
    go [_, b] = [LineTo b]
    go _ = []
    mid (Pt ax ay) (Pt bx by) = Pt ((ax + bx) / 2) ((ay + by) / 2)

arrowCmds :: Pt -> Pt -> Rgb -> Double -> [Cmd]
arrowCmds a@(Pt x0 y0) b@(Pt x1 y1) col w
  | len < 1e-6 = []
  | otherwise =
      [ CStroke identityA (StrokeStyle w CapRound JoinRound 4 [] 0 False) (solid col 1) [MoveTo a, LineTo shaftEnd]
      , CFill identityA NonZero (solid col 1)
          [MoveTo b, LineTo (Pt (bx + nx * half) (by + ny * half)), LineTo (Pt (bx - nx * half) (by - ny * half)), ClosePath] ]
  where
    dx = x1 - x0; dy = y1 - y0
    len = sqrt (dx * dx + dy * dy)
    ux = dx / len; uy = dy / len
    nx = -uy; ny = ux
    headL = min (len * 0.7) (max (5 * w) (w + 4))
    half = headL * 0.5
    bx = x1 - ux * headL; by = y1 - uy * headL
    -- the shaft runs a little into the head so no seam shows at its base
    shaftEnd = Pt (bx + ux * headL * 0.3) (by + uy * headL * 0.3)

kappa :: Double
kappa = 0.5522847498

ellipsePath :: Pt -> Pt -> Path
ellipsePath (Pt x0 y0) (Pt x1 y1) =
  let cx = (x0 + x1) / 2; cy = (y0 + y1) / 2
      rx = abs (x1 - x0) / 2; ry = abs (y1 - y0) / 2
  in ovalPath cx cy rx ry

circlePath :: Pt -> Double -> Path
circlePath (Pt cx cy) r = ovalPath cx cy r r

ovalPath :: Double -> Double -> Double -> Double -> Path
ovalPath cx cy rx ry =
  let kx = rx * kappa; ky = ry * kappa
  in [ MoveTo (Pt (cx + rx) cy)
     , CubicTo (Pt (cx + rx) (cy + ky)) (Pt (cx + kx) (cy + ry)) (Pt cx (cy + ry))
     , CubicTo (Pt (cx - kx) (cy + ry)) (Pt (cx - rx) (cy + ky)) (Pt (cx - rx) cy)
     , CubicTo (Pt (cx - rx) (cy - ky)) (Pt (cx - kx) (cy - ry)) (Pt cx (cy - ry))
     , CubicTo (Pt (cx + kx) (cy - ry)) (Pt (cx + rx) (cy - ky)) (Pt (cx + rx) cy)
     , ClosePath ]

-- Text: the face's glyph outlines, laid out left to right line by line from
-- the top-left point, with a thin outline in the contrasting colour under
-- the fill so a message reads on any background.
data TextLay = TextLay
  { tlGlyphs :: [Glyph]
  , tlLineH  :: !Double
  , tlAsc    :: !Double
  , tlStops  :: [[Double]] -- One x per insertion point, including each line end.
  , tlEnd    :: !Pt       -- ^ Where the next character would go (top of its line).
  }

-- Keep the original single-face constructor usable by portable callers.
-- A session resolves at most four families times four styles, once.
faceFor :: AnnoFont -> LetterStyle -> (Int,Font)
faceFor (AnnoFont key f) _ = (key,f)
faceFor (AnnoFaces key f faces) st =
  let style family = (family,lsBold st,lsItalic st)
  in fromMaybe (fromMaybe (key,f) (lookup (style EditorFine) faces)) (lookup (style (lsFamily st)) faces)

layoutText :: AnnoFont -> LetterStyle -> Double -> Pt -> Text -> TextLay
layoutText fonts st size (Pt x0 y0) txt =
  let (key,f) = faceFor fonts st
      Affine fa _ _ _ _ _ = fontMatrix f
      asc0 = fontAscent f; desc0 = fontDescent f
      asc = if asc0 > 0.3 && asc0 < 2 then asc0 else 0.8
      desc = if desc0 < 0 && desc0 > -1 then desc0 else -0.2
      gap = max 0 (min 1 (fontLineGap f))
      lineH = size * max 1.1 (asc - desc + gap)
      glyphM x bl = translateA x bl `composeA` scaleA size (-size) `composeA` fontMatrix f
      gkey g = ((key + 1) `shiftL` 17) .|. (g .&. 0x1ffff)
      tracking = size * fromIntegral (lsTracking st) / 100
      pair prev g
        | not (lsKern st) = 0
        | otherwise =
            let gp = glyphGposKerning f prev g
                delta = (if gp == 0 then glyphKerning f prev g else gp) * fa * size
            in if abs delta <= size then delta else 0
      -- Measure once. Tracking goes between glyphs, never after the last.
      measure ln =
        let step (!x,!prev,!spaces,acc) c =
              let ch = if c == '\t' then ' ' else c
                  !g = fromMaybe 0 (glyphForChar f ch)
                  adv = glyphAdvance f g * fa * size
                  adv' = if isNaN adv || adv < 0 || adv > size * 4 then size * 0.5 else adv
                  !left = if prev < 0 then x else x + tracking + pair prev g
              in (left + adv',g,if ch == ' ' then spaces+1 else spaces,(left,g,spaces) : acc)
            (width,_,n,gs) = T.foldl' step (0,-1,0::Int,[]) ln
        in (width,n,reverse gs)
      lines' = map measure (T.splitOn "\n" txt)
      longest = maximum (0 : [w | (w,_,_) <- lines'])
      lastLine = length lines' - 1
      place i (width,n,gs) =
        let bl = y0 + fromIntegral i * lineH + asc * size
            start = x0 - case lsAlign st of
              AlignCentre -> width / 2
              AlignRight -> width
              _ -> 0
            space | lsAlign st == AlignJustify && i < lastLine && n > 0 =
                      (longest-width) / fromIntegral n
                  | otherwise = 0
            offset x before = start+x+space*fromIntegral before
            stops = [offset x before | (x,_,before) <- gs] ++ [offset width n]
            glyph (x,g,before) =
              GlyphH (glyphM (offset x before) bl) (gkey g) (glyphPath f g)
                     (if g > 0 then HintBy (gkey 0) (glyphHinter f) g else NoHint)
        in (stops,map glyph gs)
      laid = zipWith place [0..] lines'
      lastX = last (fst (last laid))
  in TextLay (concatMap snd laid) lineH (asc * size) (map fst laid)
             (Pt lastX (y0 + fromIntegral (max 0 lastLine) * lineH))

textCmds :: AnnoFont -> LetterStyle -> Double -> Pt -> Text -> Rgb -> [Cmd]
textCmds f st size at txt col =
  let gs = tlGlyphs (layoutText f st size at txt)
      outline = concat [ transformPath m p | Glyph m _ p <- gs ]
      (halo,opacity) = case lsOutline st of
        OutlineBlack -> (Rgb 0 0 0,1)
        OutlineWhite -> (Rgb 255 255 255,1)
        _ -> (contrastOn col,0.55)
      width = size * fromIntegral (lsStroke st) / 100
  in if null gs then [] else
       [ CStroke identityA (StrokeStyle width CapRound JoinRound 4 [] 0 False) (solid halo opacity) outline
       | lsOutline st /= OutlineOff, not (null outline) ]
       ++ [ CGlyphs identityA (solid col 1) gs ]

-- splitOn always gives at least one line, even for an empty draft. Each
-- line's final stop accounts for the newline in the global character offset.
cursorPosition :: TextLay -> Int -> (Int,Double)
cursorPosition lay = go 0 (tlStops lay)
  where
    go row (xs:rest) n
      | n < length xs || null rest = (row, xs !! min (length xs-1) (max 0 n))
      | otherwise = go (row+1) rest (n-length xs)
    go _ [] _ = (0,0)

nearestStop :: TextLay -> Int -> Double -> Int
nearestStop lay row x =
  let (above,linesFromRow) = splitAt row (tlStops lay)
      line = head linesFromRow
      nearer best@(_,a) next@(_,b) = if abs (b-x) < abs (a-x) then next else best
  in sum (map length above) + fst (foldl1' nearer (zip [0..] line))

moveTextLine :: AnnoFont -> AnnoPrefs -> Int -> Draft -> Draft
moveTextLine f p delta d@DText{} =
  let lay = layoutText f (apLetters p) (draftTextWidth p d) (drAt d) (drText d)
      (row,x) = cursorPosition lay (drCursor d)
      !goal = fromMaybe x (drGoalX d)
      target = row + delta
  in if target < 0 || target >= length (tlStops lay) then d
     else d { drCursor = nearestStop lay target goal, drGoalX = Just goal }
moveTextLine _ _ _ d = d

-- Include whitespace between glyphs. Test the topmost editable label first.
textHit :: AnnoFont -> Double -> Pt -> AnnoDoc -> Maybe (Int,Anno,Int)
textHit f scale pt ad = go (adItems ad)
  where
    go items = case Seq.viewr items of
      Seq.EmptyR -> Nothing
      rest Seq.:> a
        | Just pos <- textStop f scale pt a ->
            let !i = Seq.length rest in Just (i,a,pos)
        | otherwise -> go rest

textStop :: AnnoFont -> Double -> Pt -> Anno -> Maybe Int
textStop f scale (Pt x y) a
  | SText at@(Pt _ top) txt st <- anShape a
  , y >= top - tol
  , let lay = layoutText f st (anWidth a) at txt
        rows = tlStops lay
        row = max 0 (min (length rows-1) (floor ((y-top) / tlLineH lay)))
        xs = rows !! row
  , y <= top + fromIntegral (length rows) * tlLineH lay + tol
  , x >= minimum xs - tol, x <= maximum xs + tol = Just (nearestStop lay row x)
  | otherwise = Nothing
  where tol = min 16 (3 / max 0.01 scale)

caretCmds :: Maybe AnnoFont -> AnnoPrefs -> Draft -> Double -> [Cmd]
caretCmds mf p d scale =
  let col = apColor p
      size = draftTextWidth p d
      at@(Pt _ top) = drAt d
      (Pt cx cy, h) = case mf of
        Just f -> let lay = layoutText f (apLetters p) size at (drText d)
                      (row,x) = cursorPosition lay (drCursor d)
                  in (Pt x (top + fromIntegral row * tlLineH lay), tlLineH lay)
        Nothing -> (at, size * 1.2)
      cw = max (1.5 / max 1e-6 scale) (size * 0.07)
  in [ CFill identityA NonZero (solid col 1) (rectPath (cx + cw * 0.5) cy cw h)
     , CStroke identityA (StrokeStyle (1 / max 1e-6 scale) CapButt JoinMiter 4 [] 0 False)
               (solid (contrastOn col) 0.6) (rectPath (cx + cw * 0.5) cy cw h) ]

badgeCmds :: Maybe AnnoFont -> Pt -> Int -> Rgb -> Double -> [Cmd]
badgeCmds mf c@(Pt cx cy) n col r =
  let ink = contrastOn col
      disc = [ CFill identityA NonZero (solid col 1) (circlePath c r)
             , CStroke identityA (pen (r * 0.12)) (solid ink 0.9) (circlePath c (r * 0.94)) ]
      label = T.pack (show n)
      size = if T.length label >= 2 then r * 0.95 else r * 1.15
      numCmds = case mf of
        Nothing -> []
        Just f ->
          let lay0 = layoutText f defaultLetterStyle size (Pt 0 0) label
              Pt w _ = tlEnd lay0
              asc = tlAsc lay0
              -- centre the digits' box (ascent of a figure ≈ 0.72 em)
              top = cy - (0.72 * size) / 2 - (asc - 0.72 * size)
              lay = layoutText f defaultLetterStyle size (Pt (cx - w / 2) top) label
          in [ CGlyphs identityA (solid ink 1) (tlGlyphs lay) ]
  in disc ++ numCmds

------------------------------------------------------------------------------
-- Rasterising and compositing

-- | Source pixels of a crop @(x, y, w, h)@ → a @outW × outH@ device canvas.
cropView :: (Int, Int, Int, Int) -> Int -> Int -> Affine
cropView (cx, cy, cw, ch) outW outH =
  scaleA (fromIntegral outW / fromIntegral (max 1 cw)) (fromIntegral outH / fromIntegral (max 1 ch))
    `composeA` translateA (fromIntegral (-cx)) (fromIntegral (-cy))

-- | Largest band rendered at once for overlay tiles: a 4 MP float canvas is 64 MB.
bandPixels :: Int
bandPixels = 4 * 1000 * 1000

-- | Band cap for 'flattenOnto' (2 MP = a 32 MiB float canvas, reused across
-- all bands via 'renderBandsOverST' with no intermediate RGBA 'Image'). Each
-- band re-flattens the paths that reach it, so much smaller bands cost time
-- on large drawings (1 MP: +5% on 100 page-sized drawings at 28 MP); 4 MP
-- raised the peak by 160 MB for no gain.
flattenBandPixels :: Int
flattenBandPixels = 2 * 1024 * 1024

-- The bands covering the commands' device bounds on a w×h canvas.
bandsForWith :: Int -> Affine -> Int -> Int -> [Cmd] -> [(Int, Int, Int, Int)]
bandsForWith maxPx view w h cmds = case cmdsBounds view cmds of
  Nothing -> []
  Just (Rect bx0 by0 bx1 by1)
    | any bad [bx0, by0, bx1, by1] -> []
    | otherwise ->
        let x0 = clampI 0 w (floor bx0); x1 = clampI 0 w (ceiling bx1)
            y0 = clampI 0 h (floor by0); y1 = clampI 0 h (ceiling by1)
            bw = x1 - x0
            rowsPer = max 1 (maxPx `div` max 1 bw)
        in if bw <= 0 || y1 <= y0 then []
           else [ (x0, y, bw, min y1 (y + rowsPer) - y) | y <- [y0, y0 + rowsPer .. y1 - 1] ]
  where
    bad v = isNaN v || isInfinite v
    clampI lo hi v = max lo (min hi v)

bandsFor :: Affine -> Int -> Int -> [Cmd] -> [(Int, Int, Int, Int)]
bandsFor = bandsForWith bandPixels

renderBand :: Affine -> [Cmd] -> (Int, Int, Int, Int) -> (Image, RenderStats)
renderBand view cmds (x, y, bw, bh) =
  let opts = defaultRenderOpts bw bh (translateA (fromIntegral (-x)) (fromIntegral (-y)) `composeA` view)
  in renderScene opts (Scene (Rect 0 0 (fromIntegral bw) (fromIntegral bh)) cmds [])

cutShort :: RenderStats -> Bool
cutShort st = rsExhausted st || rsTooLarge st || rsSkipped st > 0

-- | Rasterise commands (source pixels) under @view@ over a @w × h@ canvas:
-- the tiles to paint, each at its device offset, and whether anything was
-- cut short.
renderLayers :: Affine -> Int -> Int -> [Cmd] -> ([(Int, Int, Image)], Bool)
renderLayers _ _ _ [] = ([], False)
renderLayers view w h cmds =
  let rs = [ ((x, y, img), cutShort st) | b@(x, y, _, _) <- bandsFor view w h cmds
                                       , let (img, st) = renderBand view cmds b ]
  in (map fst rs, any snd rs)

-- | Paint tiles over a straight-alpha RGBA canvas held in a 'BS.ByteString'
-- (the overlay payload). The base is returned untouched when there is
-- nothing to paint or its size is wrong.
compositeBS :: Int -> Int -> BS.ByteString -> [(Int, Int, Image)] -> BS.ByteString
compositeBS _ _ base [] = base
compositeBS w h base tiles
  | w <= 0 || h <= 0 || BS.length base /= n = base
  | otherwise = BI.unsafeCreate n $ \dst -> do
      BU.unsafeUseAsCString base $ \src -> copyBytes dst (castPtr src) n
      forM_ tiles $ \(ox, oy, img) -> blendPtr dst w h ox oy img
  where n = w * h * 4

-- | Slice a sub-rectangle @(x0, y0, subW, subH)@ out of a @w × h@ RGBA
-- 'BS.ByteString' (for partial sixel hover updates without copying the whole
-- display buffer).
cropRGBA :: Int -> Int -> BS.ByteString -> Int -> Int -> Int -> Int -> BS.ByteString
cropRGBA w h src x0 y0 subW subH
  | subW <= 0 || subH <= 0 || x0 < 0 || y0 < 0 || x0 + subW > w || y0 + subH > h
    || BS.length src /= w * h * 4 = BS.empty
  | otherwise = BI.unsafeCreate (subW * subH * 4) $ \dst ->
      BU.unsafeUseAsCString src $ \sp ->
        forM_ [0 .. subH - 1] $ \ry ->
          copyBytes (dst `plusPtr` (ry * subW * 4))
                    (castPtr sp `plusPtr` (((y0 + ry) * w + x0) * 4))
                    (subW * 4)

-- | True if any pixel in an RGBA 'BS.ByteString' has alpha < 128 (sixel's
-- transparency threshold, where underlying cells must be damaged to erase old
-- hover pixels).
rgbaHasTransparent :: BS.ByteString -> Bool
rgbaHasTransparent bs = go 3
  where
    !n = BS.length bs
    go !i
      | i >= n                    = False
      | BU.unsafeIndex bs i < 128 = True
      | otherwise                 = go (i + 4)

-- | Cell-aligned bounding boxes @(dr, dc, dCols, dRows)@ relative to a
-- picture's top-left cell for a list of command groups under @view@ on a
-- @pxW × pxH@ picture with cell pixel size @(cw, ch)@.
hoverCellBoxes :: Affine -> (Int, Int) -> (Int, Int) -> [[Cmd]] -> [(Int, Int, Int, Int)]
hoverCellBoxes view (cw0, ch0) (pxW, pxH) groups
  | pxW <= 0 || pxH <= 0 = []
  | otherwise =
      let !cw = max 1 cw0
          !ch = max 1 ch0
          !picCols = (pxW + cw - 1) `div` cw
          !picRows = (pxH + ch - 1) `div` ch
          boxOf cmds = case cmdsBounds view cmds of
            Nothing -> Nothing
            Just (Rect bx0 by0 bx1 by1)
              | any (\v -> isNaN v || isInfinite v) [bx0, by0, bx1, by1] -> Nothing
              | otherwise ->
                  let !x0 = max 0 (min pxW (floor bx0))
                      !y0 = max 0 (min pxH (floor by0))
                      !x1 = max 0 (min pxW (ceiling bx1))
                      !y1 = max 0 (min pxH (ceiling by1))
                  in if x1 <= x0 || y1 <= y0
                       then Nothing
                       else
                         let !dc0 = x0 `div` cw
                             !dr0 = y0 `div` ch
                             !dc1 = min picCols ((x1 + cw - 1) `div` cw)
                             !dr1 = min picRows ((y1 + ch - 1) `div` ch)
                         in if dc1 <= dc0 || dr1 <= dr0
                              then Nothing
                              else Just (dr0, dc0, dc1 - dc0, dr1 - dr0)
      in mergeCellBoxes (mapMaybe boxOf groups)

-- | Merge overlapping or touching @(r, c, cols, rows)@ cell boxes to a fixed
-- point while keeping distant boxes separate.
mergeCellBoxes :: [(Int, Int, Int, Int)] -> [(Int, Int, Int, Int)]
mergeCellBoxes = foldr insertBox []
  where
    touches (r1, c1, w1, h1) (r2, c2, w2, h2) =
      r1 <= r2 + h2 && r2 <= r1 + h1 && c1 <= c2 + w2 && c2 <= c1 + w1
    joinBox (r1, c1, w1, h1) (r2, c2, w2, h2) =
      let !r0 = min r1 r2; !c0 = min c1 c2
          !rE = max (r1 + h1) (r2 + h2); !cE = max (c1 + w1) (c2 + w2)
      in (r0, c0, cE - c0, rE - r0)
    insertBox b acc =
      let (hit, miss) = partition (touches b) acc
      in if null hit
           then b : miss
           else insertBox (foldl' joinBox b hit) miss

blendPtr :: Ptr Word8 -> Int -> Int -> Int -> Int -> Image -> IO ()
blendPtr dst w h ox oy (Image tw th _ pix)
  | numPix /= tw * th * 4 = pure ()
  | otherwise =
      forM_ [max 0 (-oy) .. min th (h - oy) - 1] $ \ty ->
        let dy = oy + ty
            loop tx
              | tx >= min tw (w - ox) = pure ()
              | otherwise = do
                  let s = (ty * tw + tx) * 4
                      sa = fromIntegral (unsafeAt pix (s + 3)) :: Int
                  when (sa > 0) $ do
                    let d = (dy * w + ox + tx) * 4
                    if sa >= 255
                      then do
                        pokeByteOff dst d (unsafeAt pix s)
                        pokeByteOff dst (d + 1) (unsafeAt pix (s + 1))
                        pokeByteOff dst (d + 2) (unsafeAt pix (s + 2))
                        pokeByteOff dst (d + 3) (255 :: Word8)
                      else do
                        dr <- peekByteOff dst d :: IO Word8
                        dg <- peekByteOff dst (d + 1) :: IO Word8
                        db <- peekByteOff dst (d + 2) :: IO Word8
                        da <- peekByteOff dst (d + 3) :: IO Word8
                        let (r, g, b, a) = over sa (fromIntegral (unsafeAt pix s)) (fromIntegral (unsafeAt pix (s + 1)))
                                                (fromIntegral (unsafeAt pix (s + 2)))
                                                (fromIntegral da) (fromIntegral dr) (fromIntegral dg) (fromIntegral db)
                        pokeByteOff dst d r
                        pokeByteOff dst (d + 1) g
                        pokeByteOff dst (d + 2) b
                        pokeByteOff dst (d + 3) a
                  loop (tx + 1)
        in loop (max 0 (-ox))
  where numPix = let (lo, hi) = bounds pix in hi - lo + 1

-- Straight-alpha "over": source (alpha sa, colour) over destination.
over :: Int -> Int -> Int -> Int -> Int -> Int -> Int -> Int -> (Word8, Word8, Word8, Word8)
over sa sr sg sb da dr dg db =
  let t = da * (255 - sa)                 -- destination weight, ×255
      outA = sa * 255 + t                 -- ×255
      ch s d = if outA <= 0 then 0 else fromIntegral (min 255 ((s * sa * 255 + d * t + outA `div` 2) `div` outA))
  in (ch sr dr, ch sg dg, ch sb db, fromIntegral (min 255 ((outA + 127) `div` 255)))
{-# INLINE over #-}

-- | The picture with its annotations, at the base's resolution: what a save
-- or a copy writes. @view@ maps source pixels to the base's pixels (a
-- reduced decode is smaller than the source). 'Left' when the drawing could
-- not be rendered whole: a save is refused rather than silently truncated.
-- Also a 'Left' unless the base is exactly @w × h × 4@ bytes indexed from 0
-- (each side within 'maxPixels' first, so the product cannot overflow):
-- what comes back is written and cropped from 0-based offsets.
flattenOnto :: Maybe AnnoFont -> Affine -> Int -> Int -> UArray Int Word8 -> [Anno] -> Either String (UArray Int Word8)
flattenOnto mf view w h base annos
  | w <= 0 || h <= 0 || w > maxPixels || h > maxPixels
    || bounds base /= (0, w * h * 4 - 1) = Left "the picture's pixels are not the expected size"
  | null cmds = Right base
  | otherwise = runST $ do
      buf <- thaw base :: ST s (STUArray s Int Word8)
      r <- renderBandsOverST view cmds (bandsForWith flattenBandPixels view w h cmds) buf w h
      case r of
        Just e  -> pure (Left e)
        Nothing -> Right <$> unsafeFreeze buf
  where
    cmds = annosCmds mf annos

-- | Eyedropper: sample the composited RGB colour under @pt@ (full-resolution
-- source pixels), blending any committed annotations over the base pixel via
-- a single 1×1 rasterised tile.
sampleCompositedRgb :: Maybe AnnoFont -> Image -> Int -> [Anno] -> Pt -> Rgb
sampleCompositedRgb mf (Image iw ih _ pix) den0 annos (Pt sx sy)
  | iw <= 0 || ih <= 0 || bounds pix /= (0, iw * ih * 4 - 1) = Rgb 0 0 0
  | otherwise =
      let !den = max 1 den0
          !denD = fromIntegral den :: Double
          !bx = max 0 (min (iw - 1) (floor (sx / denD)))
          !by = max 0 (min (ih - 1) (floor (sy / denD)))
          !off = (by * iw + bx) * 4
          !br = unsafeAt pix off
          !bg = unsafeAt pix (off + 1)
          !bb = unsafeAt pix (off + 2)
          !ba = unsafeAt pix (off + 3)
          cmds = annosCmds mf annos
      in if null cmds
           then Rgb br bg bb
           else
             let (Image tw th _ tpix, _) = renderBand (scaleA (1 / denD) (1 / denD)) cmds (bx, by, 1, 1)
             in if tw == 1 && th == 1 && bounds tpix == (0, 3)
                  then let !sa = fromIntegral (unsafeAt tpix 3) :: Int
                       in if sa <= 0
                            then Rgb br bg bb
                            else if sa >= 255
                              then Rgb (unsafeAt tpix 0) (unsafeAt tpix 1) (unsafeAt tpix 2)
                              else let (r, g, b, _) = over sa (fromIntegral (unsafeAt tpix 0))
                                                              (fromIntegral (unsafeAt tpix 1))
                                                              (fromIntegral (unsafeAt tpix 2))
                                                              (fromIntegral ba) (fromIntegral br)
                                                              (fromIntegral bg) (fromIntegral bb)
                                   in Rgb r g b
                  else Rgb br bg bb

------------------------------------------------------------------------------
-- Saving

-- | The formats a picture can be written in.
data SaveFmt = SavePng | SaveJpeg
  deriving (Eq, Show)

-- | The format a file name asks for: @.png@, @.jpg@, @.jpeg@ (any case).
saveFmtForPath :: FilePath -> Maybe SaveFmt
saveFmtForPath p = case map toLower (takeExtension p) of
  ".png"  -> Just SavePng
  ".jpg"  -> Just SaveJpeg
  ".jpeg" -> Just SaveJpeg
  _       -> Nothing

saveFmtName :: SaveFmt -> String
saveFmtName SavePng = "PNG"
saveFmtName SaveJpeg = "JPEG"

-- | Could the file this picture was decoded from be written back in its own
-- format? (The decoder's format tag, 'imgFmt'.)
writableSource :: String -> Bool
writableSource f = f == "PNG" || f == "JPEG"

------------------------------------------------------------------------------
-- Toolbar

-- | One clickable (or not) piece of the image edit toolbar.
data TbItem
  = TbTool !Tool
  | TbText !TextControl | TbTextSize !Int
  | TbField | TbHue
  | TbSlot !ColourSlot | TbSwap | TbHex | TbSample | TbPickerClose
  | TbCrop     -- ^ Start a crop (@x@).
  | TbFill
  | TbSwatch !Rgb
  | TbCustom
    -- ^ The custom-colour well: @#@, painted in the custom colour once there
    -- is one. A click picks that colour, or edits it when it is the current
    -- one (or there is none yet).
  | TbSizeDown
  | TbSize
  | TbSizeUp
  | TbUndo
  | TbRedo
  | TbCopy
  | TbSave
  | TbDone
  | TbSep
    -- The crop bar (while a crop frame is being set)
  | TbCropLabel  -- ^ "Crop", in the active style: which bar this is.
  | TbRotL       -- ^ Turn 1° anticlockwise.
  | TbAngle      -- ^ The angle (not a button).
  | TbRotR       -- ^ Turn 1° clockwise.
  | TbCropReset
  | TbCropSize   -- ^ The size the crop makes (not a button).
  | TbApply
  | TbCancel
  deriving (Eq, Show)

-- | Not buttons: the toolbar's readouts and separators.
tbInert :: TbItem -> Bool
tbInert it = it `elem` [TbSep, TbSize, TbAngle, TbCropSize, TbCropLabel]

-- Cell rectangles shared by the compositor and hit testing. On a short
-- terminal every control remains available in the single-row variant.
paletteWidth, paletteHeight, pickerWidth :: Int
paletteWidth = 10
paletteHeight = 12
pickerWidth = 28

paletteSize :: Int -> Int -> AnnoPrefs -> (Int,Int)
paletteSize cols rows p =
  (if (apTextOpen p || isJust (apPicker p)) && cols >= 30 then min cols (paletteWidth + pickerWidth) else paletteWidth,
   if rows >= 22 then 22 else paletteHeight)

slotColour :: AnnoPrefs -> Rgb
slotColour p | apPicker p == Just Secondary = apSecondary p
             | otherwise = apColor p

chooseColour :: Rgb -> AnnoPrefs -> AnnoPrefs
chooseColour c p
  | apPicker p == Just Secondary = rememberColour c p { apSecondary = c }
  | otherwise = pickColor c p

rememberColour :: Rgb -> AnnoPrefs -> AnnoPrefs
rememberColour c p =
  let !recent = Seq.take 8 (c Seq.<| Seq.filter (/= c) (apRecent p))
  in p { apRecent = recent }

-- Inspect at most 256 pixels once when opening the picker. Bin nearby
-- colours together and retain only seven strict RGB values, never the image.
imageSwatches :: Image -> Seq Rgb
imageSwatches (Image w h _ pixels)
  | w <= 0 || h <= 0 || bounds pixels /= (0,w*h*4-1) = Seq.empty
  | otherwise =
  let add bins (x,y) =
        let k = 4 * ((y*h `div` 16)*w + x*w `div` 16)
            !c@(Rgb r g b) = Rgb (unsafeAt pixels k) (unsafeAt pixels (k+1)) (unsafeAt pixels (k+2))
            key = sum [fromIntegral (v `div` 32) * n | (v,n) <- [(r,64),(g,8),(b,1)]]
        in if unsafeAt pixels (k+3) == 0 then bins
           else IM.insertWith (\_ (n,col) -> let !m = n+1 in (m,col)) key (1::Int,c) bins
      counts = foldl' add IM.empty [(x,y) | x <- [0..15], y <- [0..15]]
      -- Prefer frequent colours, then reward distance from previous
      -- choices so a mostly blue sky can still offer a yellow star.
      distance (Rgb r g b) (Rgb x y z) =
        let sq a d = let v = fromIntegral a - fromIntegral d :: Double in v*v
        in sq r x + sq g y + sq b z
      choose 0 _ = []
      choose _ [] = []
      choose n candidates =
        let score (freq,dist,_) = dist * sqrt (fromIntegral freq)
            (_,_,best) = foldl1 (\a b -> if score a >= score b then a else b) candidates
            rest = [(freq,min dist (distance c best),c) | (freq,dist,c) <- candidates, c /= best]
        in best : choose (n-1) rest
      brightness (Rgb r g b) = sum (map fromIntegral [r,g,b]) :: Int
      colours = choose (7::Int) [(freq,200000,c) | (freq,c) <- IM.elems counts]
  in Seq.fromList (sortOn brightness colours)

-- Normalised hue, saturation and value for the two selection rings.
colourHSV :: Rgb -> (Double,Double,Double)
colourHSV (Rgb r g b) =
  let (a,d,e) = (fromIntegral r,fromIntegral g,fromIntegral b) :: (Double,Double,Double)
      hi = max a (max d e)
      lo = min a (min d e)
      hue | hi == lo = 0
          | a == hi = (d-e)/(hi-lo)
          | d == hi = 2+(e-a)/(hi-lo)
          | otherwise = 4+(a-d)/(hi-lo)
  in ((if hue < 0 then hue+6 else hue)/6, if hi == 0 then 0 else (hi-lo)/hi, hi/255)

spectrumColour :: TbItem -> Rgb -> Double -> Double -> Rgb
spectrumColour item c u v =
  let (hue,_,_) = colourHSV c
      (h,sat,val) = if item == TbHue then (6*u,1,1) else (6*hue,u,1-v)
      channel n = let z = n+h
                      k = z-6*fromIntegral (floor (z/6) :: Int)
                  in round (255*val*(1-sat*max 0 (min 1 (min k (4-k)))))
  in Rgb (channel 5) (channel 3) (channel 1)

paletteCells :: Int -> Int -> AnnoPrefs -> [(Int,Int,Int,Int,TbItem,String)]
paletteCells cols rows p =
  let dy = if rows == paletteHeight then 1 else 2
      pair row a b = [(0,row,5,dy,a,""),(5,row,5,dy,b,"")]
      y = 1+7*dy
      base = [(0,0,7,1,TbSep,""),(7,0,3,1,TbDone,"x")]
          ++ concat [pair (1+i*dy) (TbTool a) (TbTool b) | (i,(a,b)) <- zip [0..]
              [(TPen,TMarker),(TLine,TArrow),(TRect,TEllipse),(TText,TCounter),(TClone,THeal),
               (TMove,TEraser),(TBlur,TPixelate)]]
          ++ [(0,y,3,1,TbSizeDown,"-"),(3,y,4,1,TbSize,show (apSize p)),(7,y,3,1,TbSizeUp,"+"),
              (0,y+1,4,dy,TbSlot Primary,""),(4,y+1,3,dy,TbSlot Secondary,""),(7,y+1,3,dy,TbSwap,"")]
          ++ pair (y+1+dy) TbFill TbCrop ++ pair (y+1+2*dy) TbUndo TbRedo
      -- The detached colour card leaves one column between it and the
      -- tools, then one column of padding either side of its contents.
      left = paletteWidth + 2
      width = cols-left-1
      title i txt = (left,i,width,1,TbSep,txt)
      chips i cs = [(left+j*width `div` n,i,(j+1)*width `div` n-j*width `div` n,dy,TbSwatch c,"")
                   | let n = length cs, (j,c) <- zip [0..] cs]
      c0@(Rgb r g b) = slotColour p
      tint n = let mix v = fromIntegral (((100-abs n)*fromIntegral v + max 0 n*255) `div` (100::Int))
               in Rgb (mix r) (mix g) (mix b)
      shades = map tint [85,50,0,-35,-65] ++ [Rgb (255-r) (255-g) (255-b),contrastOn c0]
      recent = take 7 (toList (apRecent p) ++ filter (`notElem` apRecent p) palette)
      fieldH = if dy == 2 then 6 else 3
      hueY = dy+fieldH
      hexY = hueY+dy
      first = hexY+dy
      group i label cs =
        let row = first+i*(dy+1)
        in title row label : chips (row+1) cs
      heading = if apPicker p == Just Secondary then "Secondary colour" else "Primary colour"
      extra = [(left,0,width-3,dy,TbSep,heading),(cols-4,0,4,dy,TbPickerClose,""),
               (left,dy,width,fieldH,TbField,""),(left,hueY,width,dy,TbHue,""),
               (left,hexY,width-5,dy,TbHex,map toUpper (T.unpack (rgbHex c0))),
               (cols-6,hexY,5,dy,TbSample,"")]
           ++ group 0 "From this image" (toList (apSamples p))
           ++ group 1 "Shades & contrast" shades
           ++ group 2 "Recent & quick colours" recent
      -- Two one-row captions and ten button rows fit both heights.
      letters = apLetters p
      controls row choices =
        [(left+j*width `div` n,row,(j+1)*width `div` n-j*width `div` n,dy,it,txt)
        | let n = length choices, (j,(it,txt)) <- zip [0..] choices]
      buttons row = controls row . map (\(cmd,txt) -> (TbText cmd,txt))
      stepper row item txt =
        [(left,row,4,dy,item (-1),"-"),(left+4,row,width-8,dy,TbSep,txt),
         (cols-5,row,4,dy,item 1,"+")]
      fontY = dy+1
      outlineY = fontY+5*dy+1
      tracking = lsTracking letters
      textCells =
        [(left,0,width-3,dy,TbSep,"Text properties"),(cols-4,0,4,dy,TbPickerClose,""),
         title dy "Font family"]
        ++ buttons fontY [(SetFamily SystemSans,"Sans"),(SetFamily SystemSerif,"Serif")]
        ++ buttons (fontY+dy) [(SetFamily EditorFine,"Fine"),(SetFamily EditorMono,"Mono")]
        ++ buttons (fontY+2*dy) [(ToggleBold,"Bold"),(ToggleItalic,"Italic")]
        ++ stepper (fontY+3*dy) TbTextSize ("Size " ++ show (round (textPx (apSize p)) :: Int) ++ " px")
        ++ buttons (fontY+4*dy) [(SetAlign a,"") | a <- [AlignLeft,AlignCentre,AlignRight,AlignJustify]]
        ++ [title (outlineY-1) "Outline"]
        ++ buttons outlineY [(SetOutline o,label) | (o,label) <-
              [(OutlineOff,"Off"),(OutlineAuto,"Auto"),(OutlineBlack,"Black"),(OutlineWhite,"White")]]
        ++ stepper (outlineY+dy) (TbText . StrokeStep . (*2)) ("Width " ++ show (lsStroke letters) ++ "%")
        ++ stepper (outlineY+2*dy) (TbText . TrackingStep . (*2))
             ("Spacing " ++ (if tracking > 0 then "+" else "") ++ show tracking ++ "%")
        ++ buttons (outlineY+3*dy) [(ToggleKern,"Kerning"),(ResetLetters,"Reset")]
  in base ++ if cols <= paletteWidth then [] else if apTextOpen p then textCells else extra


-- Absolute pixels within the overlay, frontmost first. The primary well
-- overlaps the secondary, and the colour chips divide the row evenly
-- even when the column count isn't a multiple of seven.
paletteRects :: Int -> Int -> Int -> Int -> AnnoPrefs -> [(Int,Int,Int,Int,TbItem,String)]
paletteRects cols rows cw ch p = map place cells
  where
    cells = paletteCells cols rows p
    place (c,r,n,m,it,label) =
      let x = c*cw; y = r*ch; w = n*cw; h = m*ch
          side = min (4*cw) (max 1 (h*4 `div` 5))
          rect = case it of
            TbSlot Primary -> (cw `div` 2,y,side,side)
            TbSlot Secondary -> (6*cw-side,y+h-side,side,side)
            TbSwatch _ ->
              let xs = [a | (a,b,_,_,TbSwatch _,_) <- cells, b == r]
                  edge j = 12*cw + j*((cols-13)*cw) `div` length xs
                  i = length (filter (<c) xs)
              in (edge i,y,edge (i+1)-edge i,h)
            _ -> (x,y,w,h)
      in case rect of (a,b,d,e) -> (a,b,d,e,it,label)

-- | A laid-out item: column (from the bar's left), width in cells, item,
-- label, and the index of the label's mnemonic letter, if it has one.
type TbCell = (Int, Int, TbItem, String, Maybe Int)

-- | What the crop bar shows: the frame's angle and the size it cuts.
data CropBar = CropBar
  { cbDeci :: !Int
  , cbSize :: !(Int, Int)
  } deriving (Eq, Show)

-- | The crop bar's readouts for a picture, while a crop frame is being set.
cropBarOf :: AnnoDoc -> Maybe CropBar
cropBarOf ad = fmap (\cd -> let f = cropEffective cd in CropBar (frDeci f) (cropOutSize f)) (adCrop ad)

-- | The key that starts a crop (as in Paint's Ctrl+Shift+X: cut out).
cropKey :: Char
cropKey = 'x'

-- | The toolbar for a bar @width@ cells wide: the tools, colours and size
-- with the actions pushed to the right edge, or, while a crop frame is
-- being set, the crop bar (angle, size, Reset, Apply, Cancel). Each is the
-- widest arrangement that fits (names spelt out, then abbreviated, then
-- the pieces with a key of their own dropped, ...). Shared by the renderer
-- and the mouse, so they cannot disagree.
toolbarLayout :: Int -> AnnoPrefs -> Maybe CropBar -> [TbCell]
toolbarLayout width p mcb = fitLevels width (maybe (mainBar p) cropBar mcb)

fitLevels :: Int -> (Int -> Int -> [TbCell]) -> [TbCell]
fitLevels width arrange =
  case [ l | l <- map (arrange width) [0 .. 5 :: Int], cellsWidth l <= width ] of
    (l : _) -> l
    [] -> takeWhile (\(c, w, _, _, _) -> c + w <= width) (arrange width 5)

cellsWidth :: [TbCell] -> Int
cellsWidth cells = case reverse cells of
  ((c, w, _, _, _) : _) -> c + w
  [] -> 0

-- Items from a column on, side by side.
placeItems :: Int -> [(TbItem, String, Maybe Int)] -> [TbCell]
placeItems _ [] = []
placeItems col ((it, lbl, mn) : rest) = let w = strCells lbl in (col, w, it, lbl, mn) : placeItems (col + w) rest

-- A left group, then a right group flush with the bar's end (or straight
-- after the left one when it does not fit).
leftRight :: Int -> [(TbItem, String, Maybe Int)] -> [(TbItem, String, Maybe Int)] -> [TbCell]
leftRight width left right =
  let leftCells = placeItems 0 left
      rightW = sum [ strCells l | (_, l, _) <- right ]
  in leftCells ++ placeItems (max (cellsWidth leftCells) (width - rightW)) right

tbSep :: (TbItem, String, Maybe Int)
tbSep = (TbSep, "\x2502", Nothing)

-- The tools, colours, size and actions, at a level of abbreviation.
-- Level 0 (spelt out) is 117..119 cells (for 1..3-digit sizes): fits a
-- 120-column terminal with every drawing tool, Clone/Heal/Crop in a separated
-- pixel-tool group, Fill, all swatches + #, size and every action. Level 1
-- (abbreviated) is 77..79 cells: fits an 80-column terminal across 1..100 px.
mainBar :: AnnoPrefs -> Int -> Int -> [TbCell]
mainBar p width lvl =
  let longTools = lvl == 0
      mnOf lbl k = findIndex ((== k) . toLower) lbl
      drawTools = [TPen .. TCounter]
      retTools  = [ t | t <- allTools, toolIsRetouch t ]
      fmtGroup ts trailLast =
        let n = length ts
        in [ let trail = if trailLast && longTools && i == n - 1 then " " else ""
                 lbl = if longTools
                         then ' ' : T.unpack (toolName t) ++ trail
                         else ' ' : toUpper (toolKey t) : trail
             in (TbTool t, lbl, mnOf lbl (toolKey t))
           | (i, t) <- zip [0 ..] ts ]
      tools = fmtGroup drawTools True
              ++ [tbSep]
              ++ fmtGroup retTools False
              ++ [ if longTools then (TbCrop, " Crop ", Nothing) else (TbCrop, [' ', toUpper cropKey, ' '], Just 1) ]
      fill = [ if lvl == 0 then (TbFill, " Fill ", Just 1) else (TbFill, " F ", Just 1) ]
      -- The custom colour lives in the # well, so the bar is as wide
      -- with one as without (picking a colour never re-lays the tools).
      sws | lvl >= 4 = [ (TbSwatch (apColor p), "  ", Nothing) ]
          | lvl == 3 = [ (TbSwatch c, "  ", Nothing) | c <- swatches p ]
          | otherwise = [ (TbSwatch c, "  ", Nothing) | c <- palette ]
                        ++ [ (TbCustom, " # ", Nothing) ]
      size = [ (TbSizeDown, "-", Nothing), (TbSize, show (apSize p), Nothing), (TbSizeUp, "+", Nothing) ]
      acts = [ (TbUndo, " Undo", Nothing) | lvl < 2 ] ++ [ (TbRedo, " Redo", Nothing) | lvl < 2 ]
             ++ [ (TbCopy, " Copy", Nothing) | lvl < 3 ]
             ++ [ (TbSave, " Save", Nothing) | lvl < 5 ]
             ++ [ (TbDone, " Done ", Nothing) ]
      -- (Fill sits with the swatches: it is how the colour is used.)
  in leftRight width (tools ++ [tbSep] ++ fill ++ sws ++ [tbSep] ++ size ++ [tbSep]) acts

-- The crop bar: what is being cut and the ways to finish.
cropBar :: CropBar -> Int -> Int -> [TbCell]
cropBar cb width lvl =
  let label = [ x | lvl < 1, x <- [(TbCropLabel, " Crop ", Nothing), tbSep] ]
      -- the angle at a fixed width, so turning never shifts the bar
      ang = let a = showDeci (cbDeci cb) in replicate (6 - strCells a) ' ' ++ a
      rot = [ (TbRotL, " \x2039 ", Nothing)
            , (TbAngle, (if lvl < 2 then " Rotate " else " ") ++ ang ++ " ", Nothing)
            , (TbRotR, " \x203A ", Nothing) ]
      reset = [ x | lvl < 4, x <- [tbSep, (TbCropReset, " Reset ", Nothing)] ]
      (cw, ch) = cbSize cb
      size = [ x | lvl < 3, x <- [tbSep, (TbCropSize, " " ++ show cw ++ "\x00D7" ++ show ch ++ " ", Nothing)] ]
      acts = [ (TbApply, " Apply ", Nothing), (TbCancel, "Cancel ", Nothing) ]
  in leftRight width (label ++ rot ++ reset ++ size) acts

-- | The toolbar item at a column of the bar, if it is a button.
toolbarHit :: Int -> AnnoPrefs -> Maybe CropBar -> Int -> Maybe TbItem
toolbarHit width p mcb col =
  case [ it | (c, w, it, _, _) <- toolbarLayout width p mcb, col >= c, col < c + w, not (tbInert it) ] of
    (it : _) -> Just it
    [] -> Nothing
