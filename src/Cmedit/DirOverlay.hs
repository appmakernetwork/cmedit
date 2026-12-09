{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The folder view's pixels (plan 0047): which picture each visible tile
-- shows (its thumbnail once one has been made, its icon until then and for
-- every file that has none), the caches behind them, and the escape output
-- that puts them on the terminal.
--
-- Driver state, kept out of "Cmedit.App" because nothing else touches it:
-- App owns one 'DirDrv', asks 'dirThumbWants' what to make next (the jobs
-- themselves are App's, through "Cmedit.Jobs"), folds results in with
-- 'dirThumbArrived', and calls 'dirOverlay' once per frame after the cell
-- diff.
--
-- A tile's label is a picture too when it is set in CMeDit Fine
-- ('Cmedit.Render.dirPixelLabel', "Cmedit.FineFont"): two rows of the
-- tile's width under the icon, transparent on kitty (the terminal lays it
-- over the cells' own background, the selection's included) and painted
-- on the background colour for sixel, which has no partial transparency.
-- Labels are cached by what they show ('LabelSpec': text, colours, sizes).
--
-- On kitty each distinct picture is uploaded once under an id of its own
-- (an icon once for every tile that shows it), and a tile is a placement of
-- it scaled to the tile's picture box, so scrolling and selection only move
-- placements. On sixel there is nothing to move: a tile whose picture,
-- position or highlight changed is sent again, and its cells are handed
-- back as damage so the diff repaints them blank first (sixel pixels
-- outlive the cells under them; the transparent parts of the new picture
-- would otherwise show the old one).
module Cmedit.DirOverlay
  ( DirDrv(..)
  , newDirDrv
  , ThumbKey
  , dirThumbWants
  , dirThumbArrived
  , dirOverlay
  , padCentre
  , maxThumbCacheBytes
  , maxKittyResident
  ) where

import Control.Monad (foldM, forM, when)
import Data.ByteString.Builder (Builder)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import Data.IORef
import qualified Data.Map.Strict as M
import qualified Data.Text as T
import Data.Maybe (fromMaybe)
import Foreign.Ptr (plusPtr)
import Foreign.Marshal.Utils (fillBytes, copyBytes)

import Data.Word (Word8)

import Cmedit.Caps (TermCaps(..))
import Cmedit.DirView (DirView(..), DirEntry(..), Grid(..))
import qualified Cmedit.DirView as DV
import Cmedit.Editor (Editor(..), dirGrid, dirOverlayActive, resolvedTheme)
import Cmedit.FineFont (LabelSpec(..), LabelLine(..), labelPpem, labelWidth, renderLabel)
import Cmedit.Render (Theme(..), themeFor, isDarkTheme, dirPixelLabel)
import Cmedit.Types (Color(..), Style(..))
import Cmedit.Gfx (KittyPayload, kittyTransmit, kittyPlaceCells, kittyDeletePlacement, kittyDeleteImage, sixelPlace)
import Cmedit.Icons (IconKind, iconImage)
import Cmedit.Thumb (thumbnailable)
import Cmedit.VecView (imageRGBA)

-- | A thumbnail request: the file, its size when listed (a changed size
-- makes a new one; -1 when unknown, as for a search hit), and the picture
-- box in pixels.
type ThumbKey = (FilePath, Integer, Int, Int)

-- | What a tile shows.
data Pic = PicIcon !IconKind !Int !Int | PicThumb !ThumbKey | PicLabel !LabelSpec
  deriving (Eq, Ord, Show)

data DirDrv = DirDrv
  { ddThumbs   :: !(IORef (M.Map ThumbKey (Maybe BS.ByteString, Int)))
    -- ^ Finished thumbnails (box-sized RGBA, or 'Nothing': the file has none
    --   and shows its icon), with a use stamp; at most 'maxThumbCacheBytes'.
  , ddIcons    :: !(IORef (M.Map (IconKind, Int, Int) (Maybe BS.ByteString)))
    -- ^ Icon rasters by kind and box. A few dozen kinds times the zoom steps
    --   in use: small, and never evicted.
  , ddInFlight :: !(IORef (M.Map Int ThumbKey))
    -- ^ Thumbnail jobs running, by slot.
  , ddKitty    :: !(IORef (M.Map Pic (Int, Int)))
    -- ^ Pictures uploaded to the terminal: image id and use stamp. At most
    --   'maxKittyResident'; the least recently placed are freed.
  , ddPlaced   :: !(IORef (M.Map Int (Int, (Int, Int), (Int, Int))))
    -- ^ Kitty placements on screen, by placement id (the tile's slot):
    --   image id, cell, cell box.
  , ddSixel    :: !(IORef (M.Map Int (Pic, Bool, (Int, Int, Int, Int))))
    -- ^ Sixel tiles on screen, by slot: picture, highlighted, cell box.
  , ddLabels   :: !(IORef (M.Map LabelSpec (Maybe BS.ByteString, Int)))
    -- ^ Label pictures with a use stamp; at most 'maxLabelCache'.
  , ddLayout   :: !(IORef (M.Map (String, String, Bool, Int, Int) (String, String)))
    -- ^ Labels' lines by name, folder, search mode, width and size (the
    --   pixel measure is the costly part of a label); at most
    --   'maxLabelCache'.
  , ddTermBg   :: !(IORef (Maybe (Word8, Word8, Word8)))
    -- ^ The terminal's background (its OSC 11 reply), for sixel labels on
    --   cells of the default colour.
  , ddNextId   :: !(IORef Int)
  , ddClock    :: !(IORef Int)
  }

newDirDrv :: IO DirDrv
newDirDrv = DirDrv <$> newIORef M.empty <*> newIORef M.empty <*> newIORef M.empty
                   <*> newIORef M.empty <*> newIORef M.empty <*> newIORef M.empty
                   <*> newIORef M.empty <*> newIORef M.empty <*> newIORef Nothing
                   <*> newIORef dirFirstId <*> newIORef 0

-- | Kitty image ids of the folder view: a range of their own, clear of the
-- single picture (1..) and the PDF strip's bands.
dirFirstId :: Int
dirFirstId = 3000000000

dirLastId :: Int
dirLastId = 4000000000

-- | Bytes of finished thumbnails kept (a 192-pixel box is 147 KiB; the
-- usual 96-pixel one 37 KiB).
maxThumbCacheBytes :: Int
maxThumbCacheBytes = 48 * 1024 * 1024

-- | Pictures left uploaded on a kitty terminal (its memory, not ours).
maxKittyResident :: Int
maxKittyResident = 600

-- | Label pictures (and label layouts) kept: a few screenfuls.
maxLabelCache :: Int
maxLabelCache = 600

-- | Placement ids of label pictures: the tile's slot plus this (kitty);
-- the same offset keys a label's sixel in 'ddSixel'.
labelSlot0 :: Int
labelSlot0 = 100000

-- | The picture box of the active grid, in pixels.
boxPx :: Grid -> (Int, Int)
boxPx g = let (cw, ch) = grCellPx g in (grIconW g * cw, grIconH g * ch)

-- | Thumbnails worth making now, most wanted first: the visible tiles, then
-- the next screenful, that have none yet and are not being made.
dirThumbWants :: DirDrv -> Editor -> IO [(ThumbKey, FilePath)]
dirThumbWants dd ed = case edDirView ed of
  Just dv | edGfxCaps ed -> do
    done <- readIORef (ddThumbs dd)
    flying <- M.elems <$> readIORef (ddInFlight dd)
    let g = dirGrid ed dv
        (bw, bh) = boxPx g
        per = grCols g * grRows g
        first = dvTop dv * grCols g
        cands = take (2 * per) (drop first (foldr (:) [] (DV.dvShown dv)))
    pure [ (k, dePath e) | e <- cands, not (deIsDir e), thumbnailable (dePath e)
                         , let k = (dePath e, fromMaybe (-1) (deSize e), bw, bh)
                         , M.notMember k done, k `notElem` flying ]
  _ -> pure []

-- | A thumbnail job finished (padded to its box already, or 'Nothing').
dirThumbArrived :: DirDrv -> ThumbKey -> Maybe BS.ByteString -> IO ()
dirThumbArrived dd k res = do
  modifyIORef' (ddInFlight dd) (M.filter (/= k))
  t <- tick dd
  modifyIORef' (ddThumbs dd) (evictBytes . M.insert k (res, t))
  where
    evictBytes m
      | sum [ maybe 0 BS.length b | (b, _) <- M.elems m ] <= maxThumbCacheBytes = m
      | otherwise = case M.toList m of
          [] -> m
          kvs -> let (oldK, _) = foldr1 (\a b -> if snd (snd a) <= snd (snd b) then a else b) kvs
                 in evictBytes (M.delete oldK m)

tick :: DirDrv -> IO Int
tick dd = atomicModifyIORef' (ddClock dd) (\n -> (n + 1, n + 1))

-- | Centre a @w x h@ RGBA picture in a transparent @bw x bh@ box (cropping
-- one that is larger).
padCentre :: Int -> Int -> Int -> Int -> BS.ByteString -> BS.ByteString
padCentre w h bw bh src
  | w == bw && h == bh && BS.length src == w * h * 4 = src
  | bw <= 0 || bh <= 0 = BS.empty
  | otherwise = BI.unsafeCreate (bw * bh * 4) $ \dst -> do
      fillBytes dst 0 (bw * bh * 4)
      let ox = (bw - w) `div` 2; oy = (bh - h) `div` 2
          x0 = max 0 ox; x1 = min bw (ox + w)
          n = max 0 (x1 - x0) * 4
      when (n > 0 && BS.length src >= w * h * 4) $
        BU.unsafeUseAsCString src $ \sp ->
          mapM_ (\y -> do
                   let sy = y - oy
                   when (sy >= 0 && sy < h) $
                     copyBytes (dst `plusPtr` ((y * bw + x0) * 4))
                               (sp `plusPtr` ((sy * w + (x0 - ox)) * 4)) n)
                [0 .. bh - 1]

-- | This frame's folder-view pixels. @enc@ turns RGBA into a kitty payload
-- (the driver's transport choice); @wiped@ says every kitty image is gone
-- (a delete-all went out, or the screen was redrawn). Returns the output,
-- if any, and the cell boxes the diff must repaint first (sixel only).
dirOverlay :: DirDrv -> TermCaps -> Editor -> Bool -> (BS.ByteString -> Int -> Int -> IO KittyPayload)
           -> IO (Maybe Builder, [(Int, Int, Int, Int)])
dirOverlay dd caps ed wiped enc = do
  kitty0 <- readIORef (ddKitty dd)
  placed0 <- readIORef (ddPlaced dd)
  six0 <- readIORef (ddSixel dd)
  -- After a wipe the terminal holds nothing of ours: forget it all (and
  -- free the ids anyway, in case the "wipe" was only a full redraw).
  let pre = if wiped then foldMap (kittyDeleteImage . fst) (M.elems kitty0) else mempty
      kitty = if wiped then M.empty else kitty0
      placed = if wiped then M.empty else placed0
      six = if wiped then M.empty else six0
  when wiped $ do
    writeIORef (ddKitty dd) M.empty
    writeIORef (ddPlaced dd) M.empty
    writeIORef (ddSixel dd) M.empty
  case edDirView ed of
    Just dv | dirOverlayActive ed, tcKittyGfx caps || tcSixel caps -> do
      let g = dirGrid ed dv
          (bw, bh) = boxPx g
          tiles = DV.visibleTiles g dv
      thumbs <- readIORef (ddThumbs dd)
      termBg <- readIORef (ddTermBg dd)
      -- each tile's picture and its bytes, and its label's when it is one
      pics <- fmap concat $ forM (zip [1 ..] tiles) $ \(slot, (i, e, box@(_, c, tw, _))) -> do
        let tk = (dePath e, fromMaybe (-1) (deSize e), bw, bh)
            sel = i == dvSel dv
            icon@(ir, _, _, ih) = DV.iconRect g box
        pic <- case M.lookup tk thumbs of
          Just (Just _, _) | not (deIsDir e) -> pure (PicThumb tk)
          _ -> pure (PicIcon (deKind e) bw bh)
        bytes <- picBytes dd thumbs pic
        lab <- if not (dirPixelLabel ed dv e) then pure [] else do
          spec <- labelSpec dd ed dv g (tcKittyGfx caps) termBg sel e tw
          lb <- labelBytes dd spec
          pure [(slot + labelSlot0, (ir + ih, c, tw, 2), sel, PicLabel spec, lb)]
        pure ((slot :: Int, icon, sel, pic, bytes) : lab)
      if tcKittyGfx caps
        then kittyFrame pre kitty placed pics
        else sixelFrame six pics
    _ -> do
      -- Covered, or not showing: kitty placements go (the uploads stay, so
      -- coming back re-places them without a byte of pixels); a sixel's
      -- cells are being repainted as glyphs, so it starts afresh.
      writeIORef (ddSixel dd) M.empty
      writeIORef (ddPlaced dd) M.empty
      let unplace = foldMap (\(p, (i, _, _)) -> kittyDeletePlacement i p) (M.toList placed)
          out = pre <> unplace
      pure (if M.null placed && not wiped then Nothing else Just out, [])
  where
    kittyFrame pre kitty placed pics = do
      t <- tick dd
      -- upload what is not on the terminal yet
      (kitty1, ups) <- foldM (\(m, acc) (_, _, _, pic, mb) -> case (M.lookup pic m, mb) of
          (Just (iid, _), _) -> pure (M.insert pic (iid, t) m, acc)
          (Nothing, Just bytes) -> do
            iid <- nextId dd
            pay <- enc bytes (fst (picDims pic)) (snd (picDims pic))
            pure (M.insert pic (iid, t) m, acc <> kittyTransmit iid (picDims pic) pay)
          (Nothing, Nothing) -> pure (m, acc))
        (kitty, mempty) pics
      let want = M.fromList [ (slot, (iid, (ir, ic), (iw, ih)))
                            | (slot, (ir, ic, iw, ih), _, pic, _) <- pics, Just (iid, _) <- [M.lookup pic kitty1] ]
          moves = mconcat [ kittyPlaceCells iid slot rc wh
                          | (slot, v@(iid, rc, wh)) <- M.toList want, M.lookup slot placed /= Just v ]
          -- a slot that now shows another image loses the old placement first
          unplace = mconcat [ kittyDeletePlacement oi slot
                            | (slot, (oi, _, _)) <- M.toList placed
                            , maybe True (\(ni, _, _) -> ni /= oi) (M.lookup slot want) ]
          -- the least recently placed uploads beyond the cap are freed
          inUse = M.fromList [ (iid, ()) | (iid, _, _) <- M.elems want ]
          over = M.size kitty1 - maxKittyResident
          victims | over <= 0 = []
                  | otherwise = take over [ (p, iid) | (p, (iid, st)) <- sortOnSnd (M.toList kitty1)
                                                     , st < t, M.notMember iid inUse ]
          kitty2 = foldr (M.delete . fst) kitty1 victims
          free = foldMap (kittyDeleteImage . snd) victims
      writeIORef (ddKitty dd) kitty2
      writeIORef (ddPlaced dd) want
      let quiet = M.size kitty1 == M.size kitty && M.null (M.difference placed want)
                  && all (\(s, v) -> M.lookup s placed == Just v) (M.toList want) && null victims
          out = pre <> ups <> unplace <> moves <> free
      pure (if quiet && not wiped then Nothing else Just out, [])
    sixelFrame six pics = do
      let want = M.fromList [ (slot, (pic, sel, rect))
                            | (slot, rect, sel, pic, Just _) <- pics ]
          changed = [ (slot, v) | (slot, v) <- M.toList want, M.lookup slot six /= Just v ]
          gone = [ b | (slot, (_, _, b)) <- M.toList six, M.notMember slot want ]
          bytesOf slot = head ([ b | (s, _, _, _, Just b) <- pics, s == slot ] ++ [BS.empty])
          out = mconcat [ sixelPlace (ir, ic) (picDims pic) (bytesOf slot)
                        | (slot, (pic, _, (ir, ic, _, _))) <- changed ]
          dmg = [ b | (_, (_, _, b)) <- changed ] ++ gone
                ++ [ b | (slot, (_, _, _)) <- changed, Just (_, _, b) <- [M.lookup slot six] ]
      writeIORef (ddSixel dd) want
      pure (if null changed then Nothing else Just out, dmg)
    sortOnSnd = foldr insertBy' []
      where insertBy' x [] = [x]
            insertBy' x (y : ys) | snd (snd x) <= snd (snd y) = x : y : ys
                                 | otherwise = y : insertBy' x ys

picDims :: Pic -> (Int, Int)
picDims (PicIcon _ w h) = (w, h)
picDims (PicThumb (_, _, w, h)) = (w, h)
picDims (PicLabel ls) = (lsW ls, lsH ls)

nextId :: DirDrv -> IO Int
nextId dd = atomicModifyIORef' (ddNextId dd) (\n -> (if n + 1 >= dirLastId then dirFirstId else n + 1, n))

-- | A picture's box-sized RGBA: a cached thumbnail, or the icon (rasterised
-- once per kind and box).
picBytes :: DirDrv -> M.Map ThumbKey (Maybe BS.ByteString, Int) -> Pic -> IO (Maybe BS.ByteString)
picBytes _ thumbs (PicThumb k) = pure (M.lookup k thumbs >>= fst)
picBytes dd _ (PicLabel ls) = labelBytes dd ls
picBytes dd _ (PicIcon kind w h) = do
  m <- readIORef (ddIcons dd)
  case M.lookup (kind, w, h) m of
    Just r -> pure r
    Nothing -> do
      let r = fmap imageRGBA (iconImage kind w h)
      case r of
        Just b -> BS.length b `seq` pure ()
        Nothing -> pure ()
      modifyIORef' (ddIcons dd) (M.insert (kind, w, h) r)
      pure r


------------------------------------------------------------------------------
-- Labels

-- | What a tile's label picture shows: its lines (split and shortened by
-- the pixel measure, as the cells are by theirs), colours from the theme
-- (the selection's for the selected tile; folders bold; a search hit's
-- folder dim), the type size for the cell height, and the background.
labelSpec :: DirDrv -> Editor -> DirView -> Grid -> Bool -> Maybe (Word8, Word8, Word8)
          -> Bool -> DirEntry -> Int -> IO LabelSpec
labelSpec dd ed dv g kitty termBg sel e tw = do
  let (cw, ch) = grCellPx g
      tn = resolvedTheme ed
      th = themeFor tn
      dark = isDarkTheme tn
      sty = if sel then thSelection th else thText th
      fg = termRGB dark termBg True (styleFg sty)
      bg = termRGB dark termBg False (styleBg sty)
      searching = DV.dvSearching dv
      dim = termRGB dark termBg True (styleFg (thGutter th))
      ppem = labelPpem ch
      wPx = max cw (tw * cw - cw)
      key = (T.unpack (deName e), T.unpack (deRel e), searching, wPx, ppem)
  lays <- readIORef (ddLayout dd)
  (l1, l2) <- case M.lookup key lays of
    Just r -> pure r
    Nothing -> do
      let r = DV.labelLines (\s -> ceiling (labelWidth ppem s)) wPx dv e
      writeIORef (ddLayout dd) (M.insert key r (if M.size lays >= maxLabelCache then M.empty else lays))
      pure r
  let bold = deIsDir e
      line2 | null l2 = []
            | searching && not sel = [LabelLine l2 dim False]
            | otherwise = [LabelLine l2 fg bold]
  pure LabelSpec { lsW = tw * cw, lsH = 2 * ch, lsLineH = ch, lsPpem = ppem
                 , lsBg = if kitty then Nothing else Just bg
                 , lsLines = LabelLine l1 fg bold : line2 }

-- | A label's RGBA, drawn once and kept ('maxLabelCache', least recently
-- used first out).
labelBytes :: DirDrv -> LabelSpec -> IO (Maybe BS.ByteString)
labelBytes dd ls = do
  m <- readIORef (ddLabels dd)
  t <- tick dd
  case M.lookup ls m of
    Just (r, _) -> do
      writeIORef (ddLabels dd) (M.insert ls (r, t) m)
      pure r
    Nothing -> do
      let r = renderLabel ls
      maybe (pure ()) (\b -> BS.length b `seq` pure ()) r
      let m' = M.insert ls (r, t) m
          m'' | M.size m' <= maxLabelCache = m'
              | otherwise = let cut = M.size m' - maxLabelCache
                                old = take cut (map fst (sortOnStamp (M.toList m')))
                            in foldr M.delete m' old
      writeIORef (ddLabels dd) m''
      pure r
  where
    sortOnStamp = map snd . M.toAscList . M.fromList . map (\(k, (_, st)) -> (st, (k, st)))

-- | A terminal colour as RGB, for pixels that must match the cells: direct
-- colours as they are, the 256-colour cube and greys by xterm's formula,
-- the sixteen ANSI colours by xterm's defaults (a terminal with its own
-- palette differs a little), and the default colours from the terminal's
-- reported background, else from the theme's light or dark.
termRGB :: Bool -> Maybe (Word8, Word8, Word8) -> Bool -> Color -> (Word8, Word8, Word8)
termRGB dark termBg isFg col = case col of
  ColorRGB r g b -> (r, g, b)
  Default | isFg -> if dark then (0xd8, 0xd8, 0xd8) else (0x20, 0x20, 0x20)
          | otherwise -> fromMaybe (if dark then (0, 0, 0) else (0xff, 0xff, 0xff)) termBg
  Color256 n -> c256 (fromIntegral n)
  Black -> c256 0; Red -> c256 1; Green -> c256 2; Yellow -> c256 3
  Blue -> c256 4; Magenta -> c256 5; Cyan -> c256 6; White -> c256 7
  BrightBlack -> c256 8; BrightRed -> c256 9; BrightGreen -> c256 10; BrightYellow -> c256 11
  BrightBlue -> c256 12; BrightMagenta -> c256 13; BrightCyan -> c256 14; BrightWhite -> c256 15
  where
    c256 :: Int -> (Word8, Word8, Word8)
    c256 n
      | n < 16 = ansi !! n
      | n < 232 = let k = n - 16
                      lv v = if v == 0 then 0 else fromIntegral (55 + 40 * v)
                  in (lv (k `div` 36), lv ((k `div` 6) `mod` 6), lv (k `mod` 6))
      | otherwise = let v = fromIntegral (8 + 10 * (n - 232)) in (v, v, v)
    ansi = [ (0, 0, 0), (205, 0, 0), (0, 205, 0), (205, 205, 0), (0, 0, 238), (205, 0, 205), (0, 205, 205), (229, 229, 229)
           , (127, 127, 127), (255, 0, 0), (0, 255, 0), (255, 255, 0), (92, 92, 255), (255, 0, 255), (0, 255, 255), (255, 255, 255) ]
