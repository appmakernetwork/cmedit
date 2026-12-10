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
-- ('Cmedit.Render.dirPixelLabel', "Cmedit.FineFont"): one row for single-line
-- names or two rows when wrapped, transparent on kitty (the terminal lays it
-- over the cells' own background, the selection's included) and painted on
-- the background colour for sixel, which has no partial transparency. Labels
-- are rasterised on demand (on kitty upload misses and sixel resends only)
-- from the bounded glyph-mask cache 'ddFontCache', so steady-state frames
-- retain no redundant label RGBA buffers.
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
  , ctxMenuSpec
  , termRGB
  , padCentre
  , maxThumbCacheBytes
  , maxKittyResident
  , menuFirstId
  , menuLastId
  , menuSlot
  , menuZ
  ) where

import Control.Monad (foldM, forM, when)
import Data.ByteString.Builder (Builder)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import Data.IORef
import qualified Data.IntMap.Strict as IM
import Data.List (foldl')
import qualified Data.Map.Strict as M
import Data.Text as T (unpack)
import Data.Maybe (fromMaybe, isJust, isNothing)
import Foreign.Ptr (plusPtr)
import Foreign.Marshal.Utils (fillBytes, copyBytes)

import Data.Word (Word8)

import Cmedit.Caps (TermCaps(..))
import Cmedit.DirView (DirView(..), DirEntry(..), Grid(..))
import qualified Cmedit.DirView as DV
import Cmedit.Editor (Editor(..), CtxMenu(..), CtxEntry(..), dirGrid, dirOverlayActive, dirTilePixels, dirPixelCtxGeom, rectsOverlap, resolvedTheme)
import Cmedit.FineFont (FineCache, LabelSpec(..), LabelLine(..), MenuBackdropKey, MenuRow(..), MenuSpec(..), blendRGB, labelDrawable, labelPpem, labelWidth, menuBackdropKey, renderLabelCached, renderMenuBackdrop, renderMenuOverCached)
import Cmedit.Render (Theme(..), themeFor, isDarkTheme, dirPixelLabel)
import Cmedit.Types (Color(..), Style(..))
import Cmedit.Gfx (KittyPayload, kittyTransmit, kittyPlaceCells, kittyPlaceCellsZ, kittyDeletePlacement, kittyDeleteImage, sixelPlace)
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
  , ddFontCache :: !(IORef (Maybe FineCache))
    -- ^ Bounded single-ppem glyph-mask cache for CMeDit Fine labels and
    --   menus (~30 KiB active; cleared on wipe or leaving folder view).
  , ddLayout   :: !(IORef (M.Map (String, String, Bool, Int, Int) (String, String)))
    -- ^ Labels' lines by name, folder, search mode, width and size (the
    --   pixel measure is the costly part of a label); at most
    --   'maxLabelCache'.
  , ddTermBg   :: !(IORef (Maybe (Word8, Word8, Word8)))
    -- ^ The terminal's background (its OSC 11 reply), for sixel labels on
    --   cells of the default colour.
  , ddMenuKitty    :: !(IORef (M.Map MenuSpec (Int, Int)))
    -- ^ Context-menu pictures uploaded on kitty: image id (in
    --   'menuFirstId'..'menuLastId') and use stamp; at most 'maxMenuResident'.
  , ddMenuPlaced   :: !(IORef (Maybe (Int, (Int, Int), (Int, Int))))
    -- ^ Kitty context-menu placement on screen (placement id 'menuSlot',
    --   layer 'menuZ'): image id, cell, cell box.
  , ddMenuSixel    :: !(IORef (Maybe (MenuSpec, (Int, Int, Int, Int))))
    -- ^ Sixel context menu on screen: spec and cell box @(r, c, w, h)@.
  , ddMenuBackdrop :: !(IORef (Maybe (MenuBackdropKey, BS.ByteString)))
    -- ^ Pre-rendered menu card + drop shadow + border while a menu is open
    --   (cleared on close), so hovering across rows skips re-blurring.
  , ddMenuNextId   :: !(IORef Int)
  , ddNextId       :: !(IORef Int)
  , ddClock        :: !(IORef Int)
  }

newDirDrv :: IO DirDrv
newDirDrv = DirDrv <$> newIORef M.empty <*> newIORef M.empty <*> newIORef M.empty
                   <*> newIORef M.empty <*> newIORef M.empty <*> newIORef M.empty
                   <*> newIORef Nothing <*> newIORef M.empty <*> newIORef Nothing
                   <*> newIORef M.empty <*> newIORef Nothing <*> newIORef Nothing
                   <*> newIORef Nothing <*> newIORef menuFirstId
                   <*> newIORef dirFirstId <*> newIORef 0

-- | Kitty image ids of the folder view: a range of their own, clear of the
-- single picture (1..) and the PDF strip's bands.
dirFirstId :: Int
dirFirstId = 3000000000

dirLastId :: Int
dirLastId = 4000000000

-- | Kitty image ids of the folder view's graphical context menu: a range of
-- their own, clear of tiles/labels ('dirFirstId'..'dirLastId'), the PDF
-- strip (100000..2000000000), image-edit layers (99900..99999) and the
-- single picture (1..).
menuFirstId :: Int
menuFirstId = 2500000000

menuLastId :: Int
menuLastId = 2600000000

-- | Placement id and z-index for the graphical context menu (clear of tile
-- slots 1.. and label slots 'labelSlot0'+; @z = 1@ sits above z = 0 tiles
-- and terminal text).
menuSlot :: Int
menuSlot = 200000

menuZ :: Int
menuZ = 1

-- | Context-menu pictures kept uploaded on kitty (hovers cycle a few rows).
maxMenuResident :: Int
maxMenuResident = 16

-- | Bytes of finished thumbnails kept (a 192-pixel box is 147 KiB; the
-- usual 96-pixel one 37 KiB).
maxThumbCacheBytes :: Int
maxThumbCacheBytes = 48 * 1024 * 1024

-- | Pictures left uploaded on a kitty terminal (its memory, not ours).
maxKittyResident :: Int
maxKittyResident = 600

-- | Label layout entries kept: a few screenfuls (~60 KiB).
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

-- | This frame's folder-view pixels. @rectDirty@ reports whether any cell
-- inside a rectangle changed in this frame's diff (for sixel menus); @enc@
-- turns RGBA into a kitty payload (the driver's transport choice); @wiped@
-- says a delete-all or full redraw went out (on sixel, where there is no
-- delete-all, previous tile and menu boxes are still returned as damage).
-- Returns the output, if any, and the cell boxes the diff must repaint first
-- (sixel only).
dirOverlay :: DirDrv -> TermCaps -> Editor -> Bool -> ((Int, Int, Int, Int) -> Bool)
           -> (BS.ByteString -> Int -> Int -> IO KittyPayload)
           -> IO (Maybe Builder, [(Int, Int, Int, Int)])
dirOverlay dd caps ed wiped rectDirty enc = do
  kitty0 <- readIORef (ddKitty dd)
  placed0 <- readIORef (ddPlaced dd)
  six0 <- readIORef (ddSixel dd)
  mKitty0 <- readIORef (ddMenuKitty dd)
  mPlaced0 <- readIORef (ddMenuPlaced dd)
  mSix0 <- readIORef (ddMenuSixel dd)
  -- After a wipe the terminal holds no kitty images of ours: forget them (and
  -- free the ids anyway, in case the "wipe" was only a full redraw). Sixel has
  -- no delete-all, so keep the old boxes to return as damage.
  let preUsed = wiped && (not (M.null kitty0) || not (M.null mKitty0))
      pre = if wiped
              then foldMap (kittyDeleteImage . fst) (M.elems kitty0)
                   <> foldMap (kittyDeleteImage . fst) (M.elems mKitty0)
              else mempty
      kitty = if wiped then M.empty else kitty0
      placed = if wiped then M.empty else placed0
      six = if wiped then M.empty else six0
      mKitty = if wiped then M.empty else mKitty0
      mPlaced = if wiped then Nothing else mPlaced0
      mSix = if wiped then Nothing else mSix0
      prevSixDmg = [ b | (_, _, b) <- M.elems six0 ] ++ maybe [] (\(_, r) -> [r]) mSix0
      wipeSixDmg = if wiped then prevSixDmg else []
  when wiped $ do
    writeIORef (ddKitty dd) M.empty
    writeIORef (ddPlaced dd) M.empty
    writeIORef (ddSixel dd) M.empty
    writeIORef (ddMenuKitty dd) M.empty
    writeIORef (ddMenuPlaced dd) Nothing
    writeIORef (ddMenuSixel dd) Nothing
    writeIORef (ddMenuBackdrop dd) Nothing
    writeIORef (ddFontCache dd) Nothing
  case edDirView ed of
    Just dv | dirOverlayActive ed, tcKittyGfx caps || tcSixel caps -> do
      let g = dirGrid ed dv
          (bw, bh) = boxPx g
          tiles = DV.visibleTiles g dv
          pal = tcPalette caps
          tilePixFor = dirTilePixels ed
      thumbs <- readIORef (ddThumbs dd)
      termBg <- readIORef (ddTermBg dd)
      -- each unoccluded tile's picture and its label's when it is one;
      -- tiles intersecting a cell-mode menu ('dirOccluders') fall back to cells in
      -- Render and are omitted here so only their placements are deleted (kitty)
      -- or damaged/re-sent on uncover (sixel). Label pixels are rendered lazily
      -- on upload misses (kitty) or resends (sixel) only.
      pics <- fmap concat $ forM (zip [1 ..] tiles) $ \(slot, (i, e, box@(_, c, tw, _))) ->
        if not (tilePixFor box) then pure [] else do
          let tk = (dePath e, fromMaybe (-1) (deSize e), bw, bh)
              sel = DV.dvTileSelected i e dv
              icon@(ir, _, _, ih) = DV.iconRect g box
          pic <- case M.lookup tk thumbs of
            Just (Just _, _) | not (deIsDir e) -> pure (PicThumb tk)
            _ -> pure (PicIcon (deKind e) bw bh)
          okPic <- picAvailable dd thumbs pic
          lab <- if not (dirPixelLabel ed dv e) then pure [] else do
            (spec, lRows) <- labelSpec dd ed dv g (tcKittyGfx caps) pal termBg sel e tw
            pure [(slot + labelSlot0, (ir + ih, c, tw, lRows), sel, PicLabel spec, labelDrawable spec)]
          pure ((slot :: Int, icon, sel, pic, okPic) : lab)
      let mMenu = ctxMenuSpec ed (tcKittyGfx caps) pal termBg
      when (isNothing mMenu) $
        writeIORef (ddMenuBackdrop dd) Nothing
      if tcKittyGfx caps
        then kittyFrame thumbs pre preUsed kitty placed mKitty mPlaced pics mMenu
        else sixelFrame thumbs six mSix wipeSixDmg pics mMenu
    _ -> do
      -- Covered, or not showing: kitty placements go (the uploads stay, so
      -- coming back re-places them without a byte of pixels); sixel has no
      -- delete-all, so every previous tile and menu box is returned as damage
      -- (even when wiped, e.g. opening a small image from the menu).
      writeIORef (ddSixel dd) M.empty
      writeIORef (ddPlaced dd) M.empty
      writeIORef (ddMenuSixel dd) Nothing
      writeIORef (ddMenuPlaced dd) Nothing
      writeIORef (ddMenuBackdrop dd) Nothing
      writeIORef (ddFontCache dd) Nothing
      let unplace = foldMap (\(p, (i, _, _)) -> kittyDeletePlacement i p) (M.toList placed)
          mUnplace = maybe mempty (\(i, _, _) -> kittyDeletePlacement i menuSlot) mPlaced
          out = pre <> unplace <> mUnplace
          hasOut = preUsed || not (M.null placed) || isJust mPlaced
      pure (if hasOut then Just out else Nothing, prevSixDmg)
  where
    kittyFrame thumbs pre preUsed kitty placed mKitty mPlaced pics mMenu = do
      t <- tick dd
      -- upload what is not on the terminal yet; labels render only on miss
      (kitty1, ups) <- foldM (\(m, acc) (_, _, _, pic, ok) -> case M.lookup pic m of
          Just (iid, _) -> pure (M.insert pic (iid, t) m, acc)
          Nothing
            | not ok -> pure (m, acc)
            | otherwise -> do
                mb <- picBytes dd thumbs pic
                case mb of
                  Nothing -> pure (m, acc)
                  Just bytes -> do
                    iid <- nextId dd
                    pay <- enc bytes (fst (picDims pic)) (snd (picDims pic))
                    pure (M.insert pic (iid, t) m, acc <> kittyTransmit iid (picDims pic) pay))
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
          kitty2 = foldl' (flip M.delete) kitty1 (map fst victims)
          free = foldMap (kittyDeleteImage . snd) victims
      writeIORef (ddKitty dd) $! kitty2
      writeIORef (ddPlaced dd) $! want
      let tileQuiet = M.size kitty1 == M.size kitty && M.null (M.difference placed want)
                      && all (\(s, v) -> M.lookup s placed == Just v) (M.toList want) && null victims
      -- Graphical context menu on layer menuZ above the tiles.
      (mOut, menuQuiet) <- case mMenu of
        Nothing -> do
          writeIORef (ddMenuPlaced dd) Nothing
          let mDel = maybe mempty (\(oi, _, _) -> kittyDeletePlacement oi menuSlot) mPlaced
          pure (mDel, isNothing mPlaced)
        Just ((y0, x0, wc, hc), ms) -> do
          (mKitty1, mUp, mId) <- case M.lookup ms mKitty of
            Just (iid, _) -> pure (M.insert ms (iid, t) mKitty, mempty, Just iid)
            Nothing -> do
              mb <- menuBytes dd ms
              case mb of
                Nothing -> pure (mKitty, mempty, Nothing)
                Just bytes -> do
                  iid <- nextMenuId dd
                  pay <- enc bytes (msW ms) (msH ms)
                  pure (M.insert ms (iid, t) mKitty, kittyTransmit iid (msW ms, msH ms) pay, Just iid)
          let wantM = fmap (\iid -> (iid, (y0, x0), (wc, hc))) mId
              mDel = case (mPlaced, wantM) of
                (Just (oi, _, _), Just (ni, _, _)) | oi /= ni -> kittyDeletePlacement oi menuSlot
                (Just (oi, _, _), Nothing) -> kittyDeletePlacement oi menuSlot
                _ -> mempty
              mPl = case wantM of
                Just v@(iid, rc, wh) | mPlaced /= Just v -> kittyPlaceCellsZ iid menuSlot rc wh menuZ
                _ -> mempty
              mOver = M.size mKitty1 - maxMenuResident
              mVictims | mOver <= 0 = []
                       | otherwise = take mOver [ (k, iid) | (k, (iid, st)) <- sortOnSnd (M.toList mKitty1)
                                                           , st < t, Just iid /= mId ]
              mKitty2 = foldl' (flip M.delete) mKitty1 (map fst mVictims)
              mFree = foldMap (kittyDeleteImage . snd) mVictims
          writeIORef (ddMenuKitty dd) $! mKitty2
          writeIORef (ddMenuPlaced dd) $! wantM
          let q = M.size mKitty1 == M.size mKitty && mPlaced == wantM && null mVictims
          pure (mUp <> mDel <> mPl <> mFree, q)
      let out = pre <> ups <> unplace <> moves <> free <> mOut
      pure (if tileQuiet && menuQuiet && not preUsed then Nothing else Just out, [])
    sixelFrame thumbs six mSix wipeSixDmg pics mMenu = do
      let want = M.fromList [ (slot, (pic, sel, rect))
                            | (slot, rect, sel, pic, True) <- pics ]
          newMenu = fmap (\(r, ms) -> (ms, r)) mMenu
          menuClosedOrMoved = case (mSix, newMenu) of
            (Just (_, oldR), Nothing) -> Just oldR
            (Just (_, oldR), Just (_, newR)) | oldR /= newR -> Just oldR
            _ -> Nothing
          -- A tile is re-sent if it changed OR if the menu just left cells
          -- overlapping it (the damage below erases those cells first).
          resend = [ (slot, v)
                   | (slot, v@(_, _, rect)) <- M.toList want
                   , M.lookup slot six /= Just v
                     || maybe False (rectsOverlap rect) menuClosedOrMoved ]
          gone = [ b | (slot, (_, _, b)) <- M.toList six, M.notMember slot want ]
      tilesOut <- fmap mconcat $ forM resend $ \(_, (pic, _, (ir, ic, _, _))) -> do
        mb <- picBytes dd thumbs pic
        pure (maybe mempty (sixelPlace (ir, ic) (picDims pic)) mb)
      let dmg0 = [ b | (_, (_, _, b)) <- resend ] ++ gone
                 ++ [ b | (slot, _) <- resend, Just (_, _, b) <- [M.lookup slot six] ]
                 ++ maybe [] (: []) menuClosedOrMoved
                 ++ wipeSixDmg
          -- Paint the menu after tiles if it changed, if any damaged tile
          -- underneath it was just repainted, or if any cell inside its box
          -- changed in this frame's diff (e.g. search counts row).
          needMenu = case newMenu of
            Nothing -> False
            Just (_, mrect) -> mSix /= newMenu || any (rectsOverlap mrect) dmg0 || rectDirty mrect
      (menuOut, sentMenu, nextMenu, extraDmg) <- case newMenu of
        Nothing -> pure (mempty, False, Nothing, [])
        Just (ms, mr@(r, c, _, _))
          | not needMenu -> pure (mempty, False, mSix, [])
          | otherwise -> do
              mb <- menuBytes dd ms
              case mb of
                Just bytes -> pure (sixelPlace (r, c) (msW ms, msH ms) bytes, True, Just (ms, mr), [])
                Nothing    -> pure (mempty, False, Nothing, maybe [] (\(_, oldR) -> [oldR]) mSix)
      writeIORef (ddSixel dd) $! want
      writeIORef (ddMenuSixel dd) $! nextMenu
      pure (if null resend && not sentMenu then Nothing else Just (tilesOut <> menuOut), dmg0 ++ extraDmg)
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

nextMenuId :: DirDrv -> IO Int
nextMenuId dd = atomicModifyIORef' (ddMenuNextId dd) (\n -> (if n + 1 >= menuLastId then menuFirstId else n + 1, n))

-- | Whether a picture can be produced (without rasterising labels eagerly).
picAvailable :: DirDrv -> M.Map ThumbKey (Maybe BS.ByteString, Int) -> Pic -> IO Bool
picAvailable _ thumbs (PicThumb k) = pure (isJust (M.lookup k thumbs >>= fst))
picAvailable _ _ (PicLabel ls) = pure (labelDrawable ls)
picAvailable dd thumbs p@(PicIcon _ _ _) = isJust <$> picBytes dd thumbs p

-- | A picture's box-sized RGBA: a cached thumbnail, an icon (rasterised once
-- per kind and box), or a label rendered on demand from 'ddFontCache'.
picBytes :: DirDrv -> M.Map ThumbKey (Maybe BS.ByteString, Int) -> Pic -> IO (Maybe BS.ByteString)
picBytes _ thumbs (PicThumb k) = pure (M.lookup k thumbs >>= fst)
picBytes dd _ (PicLabel ls) = renderLabelIO dd ls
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

-- Render a label through the driver's bounded single-ppem glyph-mask cache.
renderLabelIO :: DirDrv -> LabelSpec -> IO (Maybe BS.ByteString)
renderLabelIO dd ls = do
  fc <- readIORef (ddFontCache dd)
  let (fc', mb) = renderLabelCached fc ls
  writeIORef (ddFontCache dd) $! fc'
  pure mb

------------------------------------------------------------------------------
-- Labels

-- | What a tile's label picture shows: its lines (split and shortened by
-- the pixel measure, as the cells are by theirs), colours from the theme
-- (the selection's for the selected tile; folders bold; a search hit's
-- folder dim), the type size for the cell height, and the background.
-- Returns the spec and its height in cell rows (1 for single-line names,
-- 2 when wrapped), halving RGBA allocation and terminal VRAM for most files.
labelSpec :: DirDrv -> Editor -> DirView -> Grid -> Bool -> IM.IntMap (Word8, Word8, Word8)
          -> Maybe (Word8, Word8, Word8) -> Bool -> DirEntry -> Int -> IO (LabelSpec, Int)
labelSpec dd ed dv g kitty pal termBg sel e tw = do
  let (cw, ch) = grCellPx g
      tn = resolvedTheme ed
      th = themeFor tn
      dark = isDarkTheme tn
      sty = if sel then thSelection th else thText th
      fg = termRGB dark pal termBg True (styleFg sty)
      bg = termRGB dark pal termBg False (styleBg sty)
      searching = DV.dvSearching dv
      dim = termRGB dark pal termBg True (styleFg (thGutter th))
      ppem = labelPpem ch
      wPx = max cw (tw * cw - cw)
      key = (T.unpack (deName e), T.unpack (deRel e), searching, wPx, ppem)
  lays <- readIORef (ddLayout dd)
  (l1, l2) <- case M.lookup key lays of
    Just r -> pure r
    Nothing -> do
      let r = DV.labelLines (\s -> ceiling (labelWidth ppem s)) wPx dv e
      writeIORef (ddLayout dd) $! M.insert key r (if M.size lays >= maxLabelCache then M.empty else lays)
      pure r
  let bold = deIsDir e
      line2 | null l2 = []
            | searching && not sel = [LabelLine l2 dim False]
            | otherwise = [LabelLine l2 fg bold]
      nRows = if null line2 then 1 else 2
      spec = LabelSpec { lsW = tw * cw, lsH = nRows * ch, lsLineH = ch, lsPpem = ppem
                       , lsBg = if kitty then Nothing else Just bg
                       , lsLines = LabelLine l1 fg bold : line2 }
  pure (spec, nRows)

-- | A terminal colour as RGB, for pixels that must match the cells: direct
-- colours as they are, the 256-colour cube and greys by xterm's formula,
-- the sixteen ANSI colours from the terminal's OSC 4 palette replies (falling
-- back per index to xterm's defaults), and the default colours from the
-- terminal's reported background, else from the theme's light or dark.
termRGB :: Bool -> IM.IntMap (Word8, Word8, Word8) -> Maybe (Word8, Word8, Word8)
        -> Bool -> Color -> (Word8, Word8, Word8)
termRGB dark pal termBg isFg col = case col of
  ColorRGB r g b -> (r, g, b)
  Default | isFg -> if dark then (0xd8, 0xd8, 0xd8) else (0x20, 0x20, 0x20)
          | otherwise -> fromMaybe (if dark then (0, 0, 0) else (0xff, 0xff, 0xff)) termBg
  Color256 n -> c256 (fromIntegral n)
  Black -> ansiCol 0; Red -> ansiCol 1; Green -> ansiCol 2; Yellow -> ansiCol 3
  Blue -> ansiCol 4; Magenta -> ansiCol 5; Cyan -> ansiCol 6; White -> ansiCol 7
  BrightBlack -> ansiCol 8; BrightRed -> ansiCol 9; BrightGreen -> ansiCol 10; BrightYellow -> ansiCol 11
  BrightBlue -> ansiCol 12; BrightMagenta -> ansiCol 13; BrightCyan -> ansiCol 14; BrightWhite -> ansiCol 15
  where
    ansiCol n = fromMaybe (ansi !! n) (IM.lookup n pal)
    c256 :: Int -> (Word8, Word8, Word8)
    c256 n
      | n < 16 = ansiCol n
      | n < 232 = let k = n - 16
                      lv v = if v == 0 then 0 else fromIntegral (55 + 40 * v)
                  in (lv (k `div` 36), lv ((k `div` 6) `mod` 6), lv (k `mod` 6))
      | otherwise = let v = fromIntegral (8 + 10 * (n - 232)) in (v, v, v)
    ansi = [ (0, 0, 0), (205, 0, 0), (0, 205, 0), (205, 205, 0), (0, 0, 238), (205, 0, 205), (0, 205, 205), (229, 229, 229)
           , (127, 127, 127), (255, 0, 0), (0, 255, 0), (255, 255, 0), (92, 92, 255), (255, 0, 255), (0, 255, 255), (255, 255, 255) ]

------------------------------------------------------------------------------
-- Graphical context menu

-- | Pure description of the graphical context menu for this frame: its cell
-- rectangle @(row, col, wCells, hCells)@ (covering the exact cell box of
-- 'ctxMenuGeom', clipped to the screen) and its 'MenuSpec' (also its cache
-- key), or 'Nothing' when no graphical context menu is active. Shares all
-- guards with 'dirPixelCtxMenu' via 'dirPixelCtxGeom'.
ctxMenuSpec :: Editor -> Bool -> IM.IntMap (Word8, Word8, Word8) -> Maybe (Word8, Word8, Word8)
            -> Maybe ((Int, Int, Int, Int), MenuSpec)
ctxMenuSpec ed kitty pal termBg = do
  ((y0, x0, wCells, hCells), (wPx, hPx, cw, ch)) <- dirPixelCtxGeom ed
  cm <- edCtxMenu ed
  let tn = resolvedTheme ed
      th = themeFor tn
      dark = isDarkTheme tn
      panelBg = termRGB dark pal termBg False (styleBg (thText th))
      cardBg  = termRGB dark pal termBg False (styleBg (thMenuItem th))
      textFg  = termRGB dark pal termBg True  (styleFg (thMenuItem th))
      accelFg = termRGB dark pal termBg True  (styleFg (thMenuAccel th))
      selBg   = termRGB dark pal termBg False (styleBg (thMenuSel th))
      selFg   = termRGB dark pal termBg True  (styleFg (thMenuSel th))
      -- Subtle 1px border & hairline separator derived from the menu's own
      -- ground and ink: darker on light menus, lighter on dark menus.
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
      spec = MenuSpec
        { msW          = wPx
        , msH          = hPx
        , msCellW      = cw
        , msCellH      = ch
        , msPpem       = labelPpem ch
        , msBg         = if kitty then Nothing else Just panelBg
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
        , msRows       = map mkRow (zip [top ..] (take vis (drop top es)))
        }
  pure ((y0, x0, wCells, hCells), spec)

-- | A context menu's RGBA, rendered on demand from the cached card +
-- drop-shadow backdrop ('ddMenuBackdrop') and 'ddFontCache'. Kitty keeps
-- recently hovered states uploaded in 'ddMenuKitty', so no second host-side
-- LRU of full menu bitmaps is retained.
menuBytes :: DirDrv -> MenuSpec -> IO (Maybe BS.ByteString)
menuBytes dd ms = do
  let bk = menuBackdropKey ms
  cur <- readIORef (ddMenuBackdrop dd)
  mb <- case cur of
    Just (k, bs) | k == bk -> pure (Just bs)
    _ -> case renderMenuBackdrop ms of
      Nothing -> pure Nothing
      Just bs -> do
        BS.length bs `seq` writeIORef (ddMenuBackdrop dd) (Just (bk, bs))
        pure (Just bs)
  case mb of
    Nothing -> pure Nothing
    Just bd -> do
      fc <- readIORef (ddFontCache dd)
      let (fc', res) = renderMenuOverCached fc ms bd
      writeIORef (ddFontCache dd) $! fc'
      pure res
