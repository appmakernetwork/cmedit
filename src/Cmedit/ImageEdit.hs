{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Editing a picture: the pure model behind the image view's edit mode
-- (Edit ▸ Edit Image, @e@). Two kinds of edit share one undo history:
-- annotations drawn over the picture, and crops (optionally turned a little
-- to straighten it; the geometry and the resampler are "Cmedit.ImageCrop").
--
-- __What an annotation is.__ A vector object (a pen stroke, a line, an
-- arrow, a box, an oval, a text message, a numbered badge) in the picture's
-- /full-resolution source pixels/, so it stays put through zoom and pan and
-- is drawn at whatever resolution it is shown or saved at. Nothing here
-- touches the decoded pixels: the picture with its annotations is always
-- "the base image, then each annotation painted over it in order", and that
-- is computed where it is needed — the overlay payload (display size), the
-- half-block cell picture (cell size), a save or a copy (full size).
--
-- __What a crop is.__ The one edit that does touch pixels: the annotations
-- so far are flattened into the base, and the frame is cut out of it into a
-- new base (a driver job). The picture before it is kept as a snapshot
-- ('CropSnap') so undo can put it back; at most 'maxCropSnaps' are kept,
-- since each holds a whole picture.
--
-- __Drawing__ goes through the vector rasteriser ("Cmedit.Raster") rather
-- than ad-hoc pixel loops, so strokes, joins, arrow heads and text are
-- antialiased exactly like an SVG's. 'renderLayers' rasterises only the
-- annotations' device bounding box, in bands of at most 'bandPixels', and
-- 'compositeBS' / 'flattenOnto' paint the bands over the base with
-- straight-alpha "over". A save is never silently truncated: 'flattenOnto'
-- is a 'Left' when the rasteriser ran out of budget or dropped a command.
-- The crop frame, its shade and grid are draft commands too ('cropCmds').
--
-- __Undo.__ Annotations are only ever appended (a commit) or removed from
-- the end (an undo); a crop takes the list into its snapshot and starts an
-- empty one. So the present is "the base, then the list", the past is the
-- crop snapshots, and the redo stack ('Redo': annotations and undone crops)
-- is the only other history; both are 'Seq's bounded through 'pushHist'.
-- Each annotation and each crop carries a session-unique id: the saved
-- point ('adSaved') is the base's crop id and the list's ids, and the
-- overlay's cache key ('annoItemsKey') compares the list.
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
  , toolDrags
    -- * Colours
  , Rgb(..)
  , palette
  , colorName
  , rgbHex
  , parseHexColor
  , contrastOn
    -- * Preferences (tool, colour, size)
  , AnnoPrefs(..)
  , defaultAnnoPrefs
  , minSize
  , maxSize
  , setSize
  , cycleColor
  , pickColor
  , strokeScreenPx
  , markerScreenPx
  , textScreenPx
  , badgeScreenPx
  , toolWidth
    -- * Annotations
  , Shape(..)
  , Anno(..)
  , Draft(..)
  , AnnoDoc(..)
  , Redo(..)
  , emptyAnnoDoc
  , annoDirty
  , annoPinned
  , annoBaseFixed
  , annoEdited
  , annoVisible
  , annoItemsKey
  , savedKey
  , annoCommit
  , annoUndo
  , annoRedo
  , annoMarkSaved
  , annoNeedsFont
  , annoTouch
  , nextCounter
  , maxAnnotations
  , maxPenPoints
  , maxTextChars
    -- * Crops: the undo snapshots
  , BaseImg(..)
  , CropSnap(..)
  , maxCropSnaps
  , editUndo
  , editRedo
  , cropCommitted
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
  , draftLayerCmds
    -- * Drafts (a drag or a text entry in progress)
  , constrainEnd
  , draftAnno
  , dragStep
  , finishDrag
    -- * Fonts
  , AnnoFont(..)
  , FontState(..)
  , fontOf
    -- * Drawing
  , annoCmds
  , annosCmds
  , draftCmds
  , cropView
  , renderLayers
  , compositeBS
  , flattenOnto
  , bandPixels
    -- * Saving
  , SaveFmt(..)
  , saveFmtForPath
  , saveFmtName
  , writableSource
    -- * Toolbar
  , TbItem(..)
  , TbCell
  , CropBar(..)
  , cropBarOf
  , toolbarLayout
  , toolbarHit
  , cropKey
  ) where

import Control.Monad (forM_, when)
import Control.Monad.ST (ST, runST)
import Data.Array.Base (unsafeAt, unsafeRead, unsafeWrite, unsafeFreeze, unsafeThaw)
import Data.Array.ST (STUArray)
import Data.Array.Unboxed (UArray, bounds)
import Data.Array.MArray (thaw)
import Data.Bits (shiftL, (.|.), (.&.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import Data.Char (isHexDigit, digitToInt, toLower, toUpper)
import Data.Foldable (toList)
import Data.List (findIndex)
import Data.Maybe (fromMaybe, mapMaybe)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T
import Data.Word (Word8)
import Foreign.Marshal.Utils (copyBytes)
import Foreign.Ptr (Ptr, castPtr)
import Foreign.Storable (peekByteOff, pokeByteOff)
import Numeric (showHex)
import System.FilePath (takeExtension)

import Cmedit.Font (Font, fontMatrix, fontAscent, fontDescent, fontLineGap, glyphAdvance, glyphForChar, glyphPath)
import Cmedit.Geom
import Cmedit.History (pushHist)
import Cmedit.Image (Image(..), maxPixels)
import Cmedit.ImageCrop
import Cmedit.Raster (RenderOpts(..), RenderStats(..), defaultRenderOpts, renderScene, cmdsBounds)
import Cmedit.Scene
import Cmedit.Width (strCells)

------------------------------------------------------------------------------
-- Tools

-- | The drawing tools, in toolbar order.
data Tool
  = TPen       -- ^ Freehand line.
  | TMarker    -- ^ Wide translucent highlighter.
  | TLine
  | TArrow
  | TRect      -- ^ A box (outline, or filled with the fill toggle).
  | TEllipse   -- ^ An oval (likewise).
  | TText      -- ^ A typed message.
  | TCounter   -- ^ A numbered badge: 1, 2, 3, ... in click order.
  deriving (Eq, Show, Enum, Bounded)

allTools :: [Tool]
allTools = [minBound .. maxBound]

-- | The tool's single-key mnemonic (also underlined in the toolbar).
toolKey :: Tool -> Char
toolKey t = case t of
  TPen -> 'p'; TMarker -> 'm'; TLine -> 'l'; TArrow -> 'a'
  TRect -> 'r'; TEllipse -> 'o'; TText -> 't'; TCounter -> 'n'

toolForKey :: Char -> Maybe Tool
toolForKey c = lookup (toLower c) [ (toolKey t, t) | t <- allTools ]

toolName :: Tool -> Text
toolName t = case t of
  TPen -> "Pen"; TMarker -> "Marker"; TLine -> "Line"; TArrow -> "Arrow"
  TRect -> "Rect"; TEllipse -> "Oval"; TText -> "Text"; TCounter -> "Number"

-- | Does the tool draw by dragging (as opposed to a click: text, badges)?
toolDrags :: Tool -> Bool
toolDrags t = t `notElem` [TText, TCounter]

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

-- | The current tool, colour and size: global, like a paint program's
-- (they carry from one picture to the next), so not per document.
data AnnoPrefs = AnnoPrefs
  { apTool   :: !Tool
  , apColor  :: !Rgb
  , apSize   :: !Int          -- ^ 'minSize' .. 'maxSize'.
  , apFill   :: !Bool         -- ^ Rect and Oval draw filled.
  , apCustom :: !(Maybe Rgb)  -- ^ The last custom colour, kept as an extra swatch.
  } deriving (Eq, Show)

defaultAnnoPrefs :: AnnoPrefs
defaultAnnoPrefs = AnnoPrefs TArrow (head palette) 3 False Nothing

minSize, maxSize :: Int
minSize = 1
maxSize = 9

setSize :: Int -> AnnoPrefs -> AnnoPrefs
setSize n p = p { apSize = max minSize (min maxSize n) }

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
pickColor c p = p { apColor = c, apCustom = if c `elem` palette then apCustom p else Just c }

-- Sizes are chosen in /screen/ pixels (terminal pixels) at the zoom the
-- annotation is drawn at, then stored in source pixels: a size-3 line looks
-- the same weight whatever the zoom when it is drawn, and stays part of the
-- picture afterwards (zooming in shows it thicker, as it should).
sizeTable :: [Double] -> Int -> Double
sizeTable xs n = xs !! (max minSize (min maxSize n) - 1)

strokeScreenPx, markerScreenPx, textScreenPx, badgeScreenPx :: Int -> Double
strokeScreenPx = sizeTable [1.5, 2, 3, 4, 6, 8, 11, 14, 18]
markerScreenPx n = max 10 (strokeScreenPx n * 4)
textScreenPx = sizeTable [12, 14, 17, 20, 24, 30, 36, 46, 60]
badgeScreenPx = sizeTable [9, 10, 12, 14, 16, 19, 22, 26, 32]

-- | The size an annotation made now gets, in source pixels, given the view's
-- scale (terminal pixels per source pixel): stroke width, text size or badge
-- radius according to the tool.
toolWidth :: AnnoPrefs -> Tool -> Double -> Double
toolWidth p t scale =
  let px = case t of
        TMarker  -> markerScreenPx (apSize p)
        TText    -> textScreenPx (apSize p)
        TCounter -> badgeScreenPx (apSize p)
        _        -> strokeScreenPx (apSize p)
  in px / max 1e-6 scale

------------------------------------------------------------------------------
-- Annotations

data Shape
  = SPen ![Pt]                -- ^ Freehand, in drawing order.
  | SMarker ![Pt]
  | SLine !Pt !Pt
  | SArrow !Pt !Pt            -- ^ Tail, then the point the head touches.
  | SRect !Pt !Pt !Bool       -- ^ Opposite corners; filled?
  | SEllipse !Pt !Pt !Bool    -- ^ The bounding box's corners; filled?
  | SText !Pt !Text           -- ^ Top-left of the first line; lines split on @\\n@.
  | SCounter !Pt !Int         -- ^ Centre, number.
  deriving (Eq, Show)

-- | One committed annotation. 'anWidth' is the stroke width, the text size
-- or the badge radius, in source pixels.
data Anno = Anno
  { anId    :: !Int
  , anShape :: !Shape
  , anColor :: !Rgb
  , anWidth :: !Double
  } deriving (Eq, Show)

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
      , drScale :: !Double
      }
  deriving (Eq, Show)

-- | A picture's edits: per document, carried in its 'ImageDoc'.
data AnnoDoc = AnnoDoc
  { adOn      :: !Bool         -- ^ Image edit mode is showing for this picture.
  , adItems   :: !(Seq Anno)   -- ^ Painted in order over the base, first at the bottom.
  , adRedo    :: !(Seq Redo)   -- ^ Undone edits, most recent first.
  , adSaved   :: !(Int, Seq Int)
    -- ^ 'savedKey' when the picture was last written: the base's crop id
    -- and the annotations' ids.
  , adNextId  :: !Int          -- ^ The next annotation or crop id (never reused).
  , adGen     :: !Int          -- ^ Bumped by every visible change (the overlay's key).
  , adDraft   :: !(Maybe Draft)
  , adWritten :: !Bool
    -- ^ The document's file now holds a picture this session wrote: Ctrl+S
    -- no longer asks before replacing it, and the file is no longer the
    -- original the pixels were decoded from (nothing may re-read it into
    -- the base).
  , adCrops   :: !(Seq CropSnap)
    -- ^ The pictures before each crop still undoable, most recent first, at
    -- most 'maxCropSnaps'.
  , adBaseId  :: !Int
    -- ^ The crop the base is the result of (0: the picture as decoded).
  , adCropped :: !Bool
    -- ^ A crop was applied this session (even if undone since): the base
    -- is the session's own, so it is never re-read or refined from the file.
  , adCrop    :: !(Maybe CropDraft)
    -- ^ The crop frame being set (Crop, @x@): not an edit until applied.
  } deriving (Show)

-- | An undone edit, waiting for redo.
data Redo
  = RAnno !Anno
  | RCrop !Int !BaseImg   -- ^ An undone crop: its id and the picture it made.
  deriving (Show)

emptyAnnoDoc :: AnnoDoc
emptyAnnoDoc = AnnoDoc False Seq.empty Seq.empty (0, Seq.empty) 1 0 Nothing False Seq.empty 0 False Nothing

-- | What a write records as the saved point: the base and the list on it.
savedKey :: AnnoDoc -> (Int, Seq Int)
savedKey ad = (adBaseId ad, fmap anId (adItems ad))

-- | Unsaved changes: what the modified flag shows. A crop frame that would
-- change the picture counts (Close and Exit ask about it; Save applies it
-- first), as an iPhone's crop does.
annoDirty :: AnnoDoc -> Bool
annoDirty ad = savedKey ad /= adSaved ad || maybe False cropPending (adCrop ad)

-- | Has the picture been edited this session (annotated or cropped)?
annoEdited :: AnnoDoc -> Bool
annoEdited ad = not (Seq.null (adItems ad)) || adBaseId ad /= 0

-- | Must the base pixels stay exactly as decoded at their current scale? The
-- annotations are drawn over them, a crop made them, and (once written) the
-- file on disk no longer holds them: no parking to a coarser scale, no
-- re-reading.
annoPinned :: AnnoDoc -> Bool
annoPinned ad = adOn ad || annoBaseFixed ad || not (Seq.null (adItems ad))
  || not (Seq.null (adRedo ad)) || not (Seq.null (adCrops ad))

-- | The base can never come from the file again: this session wrote the
-- file, or cropped the picture.
annoBaseFixed :: AnnoDoc -> Bool
annoBaseFixed ad = adWritten ad || adCropped ad

-- | Is anything to be drawn over the picture?
annoVisible :: AnnoDoc -> Bool
annoVisible ad = not (Seq.null (adItems ad)) || hasDraftLayer ad

-- | Identifies the committed list (only ever appended to or popped from the
-- end, with ids never reused).
annoItemsKey :: AnnoDoc -> (Int, Int)
annoItemsKey ad = case Seq.viewr (adItems ad) of
  _ Seq.:> a -> (Seq.length (adItems ad), anId a)
  Seq.EmptyR -> (0, -1)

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
annoTouch ad = ad { adGen = adGen ad + 1 }

-- | Add an annotation (it clears the redo stack). 'Nothing' at the cap.
annoCommit :: Shape -> Rgb -> Double -> AnnoDoc -> Maybe AnnoDoc
annoCommit sh col w ad
  | Seq.length (adItems ad) >= maxAnnotations = Nothing
  | otherwise =
      let !a = Anno (adNextId ad) sh col w
      in Just (annoTouch ad { adItems = adItems ad Seq.|> a, adRedo = Seq.empty
                            , adNextId = adNextId ad + 1, adDraft = Nothing })

-- | Take back the last annotation ('Nothing' when the list is empty; see
-- 'editUndo' for crops).
annoUndo :: AnnoDoc -> Maybe AnnoDoc
annoUndo ad = case Seq.viewr (adItems ad) of
  rest Seq.:> a -> Just (annoTouch ad { adItems = rest, adRedo = pushHist maxRedo (RAnno a) (adRedo ad)
                                      , adDraft = Nothing })
  Seq.EmptyR -> Nothing

-- | Put back the last undone annotation ('Nothing' when the next redo is
-- not one: see 'editRedo').
annoRedo :: AnnoDoc -> Maybe AnnoDoc
annoRedo ad = case Seq.viewl (adRedo ad) of
  RAnno a Seq.:< rest | Seq.length (adItems ad) < maxAnnotations ->
    Just (annoTouch ad { adItems = adItems ad Seq.|> a, adRedo = rest, adDraft = Nothing })
  _ -> Nothing

-- | Entries the redo stack may hold.
maxRedo :: Int
maxRedo = maxAnnotations

-- | The picture as 'savedKey' describes it was just written to the
-- document's file.
annoMarkSaved :: (Int, Seq Int) -> AnnoDoc -> AnnoDoc
annoMarkSaved k ad = ad { adSaved = k, adWritten = True }

------------------------------------------------------------------------------
-- Crops: the base pictures undo restores

-- | A base picture: what 'Cmedit.EditorState.ImageDoc' shows and samples,
-- kept whole so undo and redo can swap it back in. (Defined here, not in
-- the editor state, so the history can hold it.)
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

-- | The picture as it was before a crop.
data CropSnap = CropSnap
  { csBase   :: !BaseImg
  , csItems  :: !(Seq Anno)   -- ^ Its annotations then (flattened into the crop).
  , csBaseId :: !Int          -- ^ Its own crop id.
  } deriving (Show)

-- | Crops undo can take back. Each snapshot holds a whole decoded picture
-- (a crop's result is never larger than what it was cut from, so the
-- snapshots and the redo stack's crops together hold at most this many
-- pictures no larger than the first): past it the oldest crop stays.
maxCropSnaps :: Int
maxCropSnaps = 3

-- | A crop was applied: @old@ (the base before it, with the annotations
-- then) becomes a snapshot, the new base (made by the driver: the old one
-- with the annotations flattened in, then cut) is the picture, with no
-- annotations of its own yet. The redo stack and the frame are gone.
cropCommitted :: BaseImg -> AnnoDoc -> AnnoDoc
cropCommitted old ad =
  let snap = CropSnap old (adItems ad) (adBaseId ad)
  in annoTouch ad { adCrops = pushHist maxCropSnaps snap (adCrops ad)
                  , adItems = Seq.empty, adRedo = Seq.empty
                  , adBaseId = adNextId ad, adNextId = adNextId ad + 1
                  , adCropped = True, adCrop = Nothing, adDraft = Nothing }

-- | Undo across both kinds of edit, given the base showing now: the last
-- annotation, else the last crop (the new base to install comes back:
-- the snapshot's). 'Nothing' when there is nothing left.
editUndo :: BaseImg -> AnnoDoc -> Maybe (AnnoDoc, Maybe BaseImg)
editUndo cur ad
  | Just ad' <- annoUndo ad = Just (ad', Nothing)
  | snap Seq.:< older <- Seq.viewl (adCrops ad) =
      Just ( annoTouch ad { adCrops = older, adItems = csItems snap, adBaseId = csBaseId snap
                          , adRedo = pushHist maxRedo (RCrop (adBaseId ad) cur) (adRedo ad)
                          , adDraft = Nothing, adCrop = Nothing }
           , Just (csBase snap) )
  | otherwise = Nothing

-- | Redo across both kinds of edit, given the base showing now.
editRedo :: BaseImg -> AnnoDoc -> Maybe (AnnoDoc, Maybe BaseImg)
editRedo cur ad = case Seq.viewl (adRedo ad) of
  RAnno _ Seq.:< _ -> fmap (\a -> (a, Nothing)) (annoRedo ad)
  RCrop cid base Seq.:< rest ->
    let snap = CropSnap cur (adItems ad) (adBaseId ad)
    in Just ( annoTouch ad { adCrops = pushHist maxCropSnaps snap (adCrops ad)
                           , adItems = Seq.empty, adBaseId = cid, adRedo = rest
                           , adDraft = Nothing, adCrop = Nothing }
            , Just base )
  Seq.EmptyL -> Nothing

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

-- | Move a drag to a new pointer position (in source pixels). Freehand tools
-- collect the point when it is at least half a screen pixel from the last.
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
  _ -> d

-- | The shape a drag would commit now; 'Nothing' for one too small to mean
-- anything (a click with a line tool).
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
  DText { drText = t } | not (T.null (T.strip t)) -> Just (SText (drAt d) t)
  _ -> Nothing

-- | The draft as an annotation, for drawing it while it is in progress (a
-- drag too small to commit still shows).
draftAnno :: AnnoPrefs -> Draft -> Maybe Anno
draftAnno p d = case d of
  DDrag { drTool = t } ->
    let w = toolWidth p t (drScale d)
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
  DText {} -> Just (Anno (-1) (SText (drAt d) (drText d)) (apColor p) (toolWidth p TText (drScale d)))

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
hasDraftLayer ad = maybe False (const True) (adDraft ad) || maybe False (const True) (adCrop ad)

-- | That layer's commands, at @scale@ terminal pixels per source pixel.
draftLayerCmds :: Maybe AnnoFont -> AnnoPrefs -> Double -> AnnoDoc -> [Cmd]
draftLayerCmds mf p scale ad =
  maybe [] (draftCmds mf p) (adDraft ad) ++ maybe [] (cropCmds scale) (adCrop ad)

------------------------------------------------------------------------------
-- Fonts

-- | The face text annotations are drawn with, and the provider's key for it
-- (which keeps glyph-cache keys unique).
data AnnoFont = AnnoFont !Int Font

instance Show AnnoFont where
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
    SText p t -> case mf of
      Just f -> textCmds f w p t col
      Nothing -> []
    SCounter c n -> badgeCmds mf c n col w

-- | A drag in progress, plus a text entry's caret.
draftCmds :: Maybe AnnoFont -> AnnoPrefs -> Draft -> [Cmd]
draftCmds mf p d = case draftAnno p d of
  Nothing -> []
  Just a -> annoCmds mf a ++ caret
  where
    caret = case d of
      DText at t _ -> caretCmds mf (toolWidth p TText (drScale d)) at t (apColor p) (drScale d)
      _ -> []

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
  , tlEnd    :: !Pt       -- ^ Where the next character would go (top of its line).
  }

layoutText :: AnnoFont -> Double -> Pt -> Text -> TextLay
layoutText (AnnoFont key f) size (Pt x0 y0) txt =
  let Affine fa _ _ _ _ _ = fontMatrix f
      asc0 = fontAscent f; desc0 = fontDescent f
      asc = if asc0 > 0.3 && asc0 < 2 then asc0 else 0.8
      desc = if desc0 < 0 && desc0 > -1 then desc0 else -0.2
      gap = max 0 (min 1 (fontLineGap f))
      lineH = size * max 1.1 (asc - desc + gap)
      glyphM x bl = translateA x bl `composeA` scaleA size (-size) `composeA` fontMatrix f
      gkey g = ((key + 1) `shiftL` 17) .|. (g .&. 0x1ffff)
      oneLine i ln =
        let bl = y0 + fromIntegral i * lineH + asc * size
            step (x, acc) c =
              let ch = if c == '\t' then ' ' else c
                  g = fromMaybe 0 (glyphForChar f ch)
                  adv = glyphAdvance f g * fa * size
                  adv' = if isNaN adv || adv < 0 || adv > size * 4 then size * 0.5 else adv
                  gl = Glyph (glyphM x bl) (gkey g) (glyphPath f g)
              in (x + adv', gl : acc)
            (xEnd, gs) = T.foldl' step (x0, []) ln
        in (xEnd, reverse gs)
      ls = T.splitOn "\n" txt
      laid = zipWith oneLine [0 :: Int ..] ls
      nLines = length ls
      lastX = case reverse laid of ((x, _) : _) -> x; [] -> x0
  in TextLay (concatMap snd laid) lineH (asc * size)
             (Pt lastX (y0 + fromIntegral (max 0 (nLines - 1)) * lineH))

textCmds :: AnnoFont -> Double -> Pt -> Text -> Rgb -> [Cmd]
textCmds f size at txt col =
  let lay = layoutText f size at txt
      gs = tlGlyphs lay
      outline = concat [ transformPath m p | Glyph m _ p <- gs ]
      halo = contrastOn col
  in if null gs then [] else
       [ CStroke identityA (StrokeStyle (size * 0.1) CapRound JoinRound 4 [] 0 False) (solid halo 0.55) outline
       | not (null outline) ]
       ++ [ CGlyphs identityA (solid col 1) gs ]

caretCmds :: Maybe AnnoFont -> Double -> Pt -> Text -> Rgb -> Double -> [Cmd]
caretCmds mf size at txt col scale =
  let (Pt cx cy, h) = case mf of
        Just f -> let lay = layoutText f size at txt in (tlEnd lay, tlLineH lay)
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
          let lay0 = layoutText f size (Pt 0 0) label
              Pt w _ = tlEnd lay0
              asc = tlAsc lay0
              -- centre the digits' box (ascent of a figure ≈ 0.72 em)
              top = cy - (0.72 * size) / 2 - (asc - 0.72 * size)
              lay = layoutText f size (Pt (cx - w / 2) top) label
          in [ CGlyphs identityA (solid ink 1) (tlGlyphs lay) ]
  in disc ++ numCmds

------------------------------------------------------------------------------
-- Rasterising and compositing

-- | Source pixels of a crop @(x, y, w, h)@ → a @outW × outH@ device canvas.
cropView :: (Int, Int, Int, Int) -> Int -> Int -> Affine
cropView (cx, cy, cw, ch) outW outH =
  scaleA (fromIntegral outW / fromIntegral (max 1 cw)) (fromIntegral outH / fromIntegral (max 1 ch))
    `composeA` translateA (fromIntegral (-cx)) (fromIntegral (-cy))

-- | Largest band rendered at once: a 4 MP float canvas is 64 MB.
bandPixels :: Int
bandPixels = 4 * 1000 * 1000

-- The bands covering the commands' device bounds on a w×h canvas.
bandsFor :: Affine -> Int -> Int -> [Cmd] -> [(Int, Int, Int, Int)]
bandsFor view w h cmds = case cmdsBounds view cmds of
  Nothing -> []
  Just (Rect bx0 by0 bx1 by1)
    | any bad [bx0, by0, bx1, by1] -> []
    | otherwise ->
        let x0 = clampI 0 w (floor bx0); x1 = clampI 0 w (ceiling bx1)
            y0 = clampI 0 h (floor by0); y1 = clampI 0 h (ceiling by1)
            bw = x1 - x0
            rowsPer = max 1 (bandPixels `div` max 1 bw)
        in if bw <= 0 || y1 <= y0 then []
           else [ (x0, y, bw, min y1 (y + rowsPer) - y) | y <- [y0, y0 + rowsPer .. y1 - 1] ]
  where
    bad v = isNaN v || isInfinite v
    clampI lo hi v = max lo (min hi v)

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
      let go [] = pure Nothing
          go (b@(x, y, _, _) : rest) =
            let (img, st) = renderBand view cmds b
            in if cutShort st then pure (Just "the drawing is too complex to render at full size")
               else blendST buf w h x y img >> go rest
      r <- go (bandsFor view w h cmds)
      case r of
        Just e -> pure (Left e)
        Nothing -> Right <$> unsafeFreeze buf
  where
    cmds = annosCmds mf annos

blendST :: STUArray s Int Word8 -> Int -> Int -> Int -> Int -> Image -> ST s ()
blendST dst w h ox oy (Image tw th _ pix)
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
                        unsafeWrite dst d (unsafeAt pix s)
                        unsafeWrite dst (d + 1) (unsafeAt pix (s + 1))
                        unsafeWrite dst (d + 2) (unsafeAt pix (s + 2))
                        unsafeWrite dst (d + 3) 255
                      else do
                        dr <- unsafeRead dst d
                        dg <- unsafeRead dst (d + 1)
                        db <- unsafeRead dst (d + 2)
                        da <- unsafeRead dst (d + 3)
                        let (r, g, b, a) = over sa (fromIntegral (unsafeAt pix s)) (fromIntegral (unsafeAt pix (s + 1)))
                                                (fromIntegral (unsafeAt pix (s + 2)))
                                                (fromIntegral da) (fromIntegral dr) (fromIntegral dg) (fromIntegral db)
                        unsafeWrite dst d r
                        unsafeWrite dst (d + 1) g
                        unsafeWrite dst (d + 2) b
                        unsafeWrite dst (d + 3) a
                  loop (tx + 1)
        in loop (max 0 (-ox))
  where numPix = let (lo, hi) = bounds pix in hi - lo + 1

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
mainBar :: AnnoPrefs -> Int -> Int -> [TbCell]
mainBar p width lvl =
  let longTools = lvl == 0
      tools = [ if longTools then (TbTool t, ' ' : T.unpack (toolName t) ++ " ", Just 1)
                             else (TbTool t, [' ', toUpper (toolKey t), ' '], Just 1)
              | t <- allTools ]
              ++ [ if longTools then (TbCrop, " Crop ", Nothing) else (TbCrop, [' ', toUpper cropKey, ' '], Just 1) ]
      fill = [ if lvl == 0 then (TbFill, " Fill ", Just 1) else (TbFill, " F ", Just 1) ]
      -- The custom colour lives in the # well, so the bar is as wide
      -- with one as without (picking a colour never re-lays the tools).
      sws | lvl >= 4 = [ (TbSwatch (apColor p), "  ", Nothing) ]
          | lvl == 3 = [ (TbSwatch c, "  ", Nothing) | c <- swatches p ]
          | otherwise = [ (TbSwatch c, "  ", Nothing) | c <- palette ]
                        ++ [ (TbCustom, " # ", Nothing) ]
      size = if lvl <= 0
               then [ (TbSizeDown, " -", Nothing), (TbSize, " " ++ show (apSize p) ++ " ", Nothing), (TbSizeUp, "+ ", Nothing) ]
               else [ (TbSizeDown, " -", Nothing), (TbSize, show (apSize p), Nothing), (TbSizeUp, "+ ", Nothing) ]
      -- One space between the actions (and one after the last), so the
      -- spelt-out bar fits a 120-column terminal (a 119-cell bar).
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
