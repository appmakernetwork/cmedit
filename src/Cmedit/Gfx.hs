-- | Pixel-graphics output: the kitty graphics protocol and sixel, both
-- hand-rolled on boot libraries (a base64 encoder, an RFC 1950 zlib
-- compressor in "Cmedit.Deflate", and a run-length sixel encoder). The image
-- view upgrades to true pixels when the terminal advertised one of these
-- ('Cmedit.Caps'); the half-block cell renderer stays underneath as the
-- universal fallback, so terminals without either see exactly what they saw
-- before.
--
-- Pure: everything here builds escape byte streams from an 'Image' or
-- 'KittyPayload'; the driver decides when to emit them and manages any
-- out-of-band shared-memory / temp-file objects.
module Cmedit.Gfx
  ( -- * Capability probe / teardown
    kittyGfxProbe
  , kittyLocalProbe
  , kittyZlibProbe
  , kittyGfxDeleteAll
    -- * Placement
  , GfxKind(..)
  , KittyPayload(..)
  , gfxFit
  , gfxFitVector
  , maxSixelVectorPixels
  , maxGfxPixels
  , maxAnimGfxPixels
  , kittyPlace
  , kittyPlacePayload
  , kittyPlaceAnim
  , kittyPlaceAnimPayload
  , kittyClientAnim
  , kittyClientAnimPayload
  , kittySwapFrame
  , kittyTransmit
  , kittyPlaceAt
  , kittyDeletePlacements
  , kittyPlaceCells
  , kittyPlaceCellsZ
  , kittyPlaceCellsCrop
  , kittyDeletePlacement
  , kittyDeleteImage
  , sixelPlace
    -- * Encoders (exposed for tests)
  , base64B
  , base64Strict
  , sixelEncode
  ) where

import Data.Bits ((.&.), (.|.), shiftL, shiftR)
import Data.ByteString.Builder (Builder, byteString, char7, intDec, string7, word8)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Foreign.Storable (pokeByteOff)
import Data.Word (Word8)
import Data.Array.ST (STUArray, newArray, readArray, writeArray)
import Data.Array.Unboxed (UArray, (!))
import Data.Array.ST (runSTUArray)
import Control.Monad (forM_, when)
import Control.Monad.ST (ST, runST)

import Cmedit.Ansi (esc, moveTo)
import Cmedit.Deflate (zlibCompress)

------------------------------------------------------------------------------
-- Kitty graphics protocol

apc :: Builder -> Builder
apc b = esc <> char7 '_' <> b <> esc <> char7 '\\'

-- | Query support: transmit a 1x1 RGB probe with the query action. A
-- supporting terminal answers @APC G i=31;OK ST@ (decoded to 'TrKittyGfx');
-- everything else ignores the APC entirely.
kittyGfxProbe :: Builder
kittyGfxProbe = apc (string7 "Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA")

-- | Query local out-of-band transport support (@t=s@ POSIX shared memory or
-- @t=t@ auto-deleted temp file) with a 1x1 RGBA (4-byte) object at @name@.
-- A local terminal that can open the object answers @APC G i=32;OK ST@
-- (decoded to 'TrKittyShm True') and unlinks it; a remote terminal (SSH /
-- isolated container) replies with an error (e.g. @ENOENT@, decoded to
-- 'TrKittyShm False') or ignores it.
kittyLocalProbe :: Char -> String -> Builder
kittyLocalProbe tchar name =
  apc (string7 "Gi=32,s=1,v=1,a=q,t=" <> char7 tchar <> string7 ",f=32;"
         <> base64B (TE.encodeUtf8 (T.pack name)))

-- | Query RFC 1950 zlib compression support (@o=z@) on direct inline
-- transmission with an 8x8 RGB (192 raw bytes) all-zero payload compressed
-- to ~90 bytes (most of it the block header). Because that is still shorter than the
-- declared 192 raw bytes, a terminal that ignores @o=z@ rejects it for
-- insufficient pixel data rather than answering OK. Supporting terminals
-- reply @APC G i=33;OK ST@ ('TrKittyZlib True').
kittyZlibProbe :: Builder
kittyZlibProbe =
  apc (string7 "Gi=33,s=8,v=8,a=q,t=d,f=24,o=z;"
         <> base64B (zlibCompress (BS.replicate (8 * 8 * 3) 0)))

-- | Delete every visible kitty-graphics placement (also safe to emit on
-- terminals that never showed one).
kittyGfxDeleteAll :: Builder
kittyGfxDeleteAll = apc (string7 "Ga=d,d=A")

-- | Which pixel protocol a placement uses.
data GfxKind = GfxKitty | GfxSixel
  deriving (Eq, Show)

-- | How one kitty image/frame's RGBA bytes are carried on the wire.
data KittyPayload
  = KpRaw !BS.ByteString      -- ^ Direct inline raw RGBA (@t=d@).
  | KpZlib !BS.ByteString     -- ^ Direct inline RFC 1950 zlib-compressed RGBA (@t=d,o=z@).
  | KpLocal !Char !String     -- ^ Out-of-band local transport (@t=s@ shm or @t=t@ temp file) naming the object.
  deriving (Eq, Show)

-- | Don't ship more pixels than this per placement: it bounds the encode +
-- transmit cost (a placement is re-sent only when the view actually changes).
maxGfxPixels :: Int
maxGfxPixels = 1200 * 1000

-- | Fit a @cw x ch@ source-pixel crop into the text area (rows/cols
-- @top,left,tw,th@) given the cell pixel size, preserving aspect: returns
-- @(row, col, cols, rows, pxW, pxH)@ — the placement cell box (centred) and
-- the pixel resolution to encode at ('maxGfxPixels'-capped, and never more
-- than the source has). When @allowUpscale@ is 'False' the crop is never
-- enlarged past native (1 device pixel per source pixel), so a small image is
-- shown at 1:1 and centred rather than blown up to fill; a user zoom crop
-- passes 'True' so a selected region still fills the view. Kept in step with
-- the cell-renderer cap in 'Cmedit.EditorState.imageFitCap'.
gfxFit :: (Int, Int) -> (Int, Int, Int, Int) -> (Int, Int) -> Bool
       -> (Int, Int, Int, Int, Int, Int)
gfxFit (pw0, ph0) (top, left, tw, th) (cw0, ch0) allowUpscale =
  let pw = max 1 pw0; ph = max 1 ph0
      cw = max 1 cw0; ch = max 1 ch0
      -- Uniform physical scale bounded by the box in both directions, capped
      -- at native resolution unless upscaling is allowed.
      scFit = min (fromIntegral (tw * pw) / fromIntegral cw)
                  (fromIntegral (th * ph) / fromIntegral ch) :: Double
      sc = if allowUpscale then scFit else min scFit 1.0
      cols = max 1 (min tw (round (fromIntegral cw * sc / fromIntegral pw)))
      rows = max 1 (min th (round (fromIntegral ch * sc / fromIntegral ph)))
      row = top + (th - rows) `div` 2
      col = left + (tw - cols) `div` 2
      -- Encode at the displayed resolution, capped, and never upscaled past
      -- the source (the terminal scales the payload into the cell box).
      dispW = cols * pw; dispH = rows * ph
      capSc = minimum [ 1.0
                      , sqrt (fromIntegral maxGfxPixels / fromIntegral (max 1 (dispW * dispH)))
                      , fromIntegral cw / fromIntegral dispW
                      , fromIntegral ch / fromIntegral dispH ] :: Double
      pxW = max 1 (round (fromIntegral dispW * capSc))
      pxH = max 1 (round (fromIntegral dispH * capSc))
  in (row, col, cols, rows, pxW, pxH)

-- | 'gfxFit' for a vector picture, whose "source" is a virtual pixel grid
-- that can be rasterised at any resolution: the payload is never capped at
-- the crop's size (at deep zoom the crop is a few hundred virtual units, and
-- capping at it would upscale a coarse raster, which is exactly what vector
-- zoom exists to avoid), only at the protocol's own bound. The two
-- protocols need different bounds. Kitty scales the payload into the cell
-- box, so a payload held to 'maxGfxPixels' still fills the box. Sixel draws
-- pixels 1:1, so a capped payload would come out /smaller/ than the box:
-- sixel gets the full display size up to 'maxSixelVectorPixels', and past
-- that the cell box itself shrinks (re-centred) to what the payload covers.
gfxFitVector :: GfxKind -> (Int, Int) -> (Int, Int, Int, Int) -> (Int, Int)
             -> (Int, Int, Int, Int, Int, Int)
gfxFitVector kind (pw0, ph0) geom@(top, left, tw, th) crop =
  let pw = max 1 pw0; ph = max 1 ph0
      (_, _, cols, rows, _, _) = gfxFit (pw, ph) geom crop True
      dispW = cols * pw; dispH = rows * ph
      area = fromIntegral (max 1 (dispW * dispH)) :: Double
  in case kind of
       GfxKitty ->
         let sc = min 1.0 (sqrt (fromIntegral maxGfxPixels / area))
             pxW = max 1 (floor (fromIntegral dispW * sc))
             pxH = max 1 (floor (fromIntegral dispH * sc))
         in (top + (th - rows) `div` 2, left + (tw - cols) `div` 2, cols, rows, pxW, pxH)
       GfxSixel ->
         let sc = min 1.0 (sqrt (fromIntegral maxSixelVectorPixels / area))
             cols' = max 1 (min cols (floor (fromIntegral cols * sc)))
             rows' = max 1 (min rows (floor (fromIntegral rows * sc)))
         in (top + (th - rows') `div` 2, left + (tw - cols') `div` 2, cols', rows', cols' * pw, rows' * ph)

-- | The largest sixel payload a vector placement sends (drawn 1:1, so this
-- is also the largest picture sixel shows): a 1920×1300 text area.
maxSixelVectorPixels :: Int
maxSixelVectorPixels = 2500 * 1000

-- Emit a direct byte payload in 4096-base64-char (3072-byte) APC chunks.
emitChunks :: (Bool -> Int -> Builder) -> BS.ByteString -> Builder
emitChunks mkHeader = go True
  where
    go first bs =
      let (now, rest) = BS.splitAt 3072 bs   -- 4096 base64 chars per chunk
          m = if BS.null rest then 0 else 1
          part = apc (mkHeader first m <> char7 ';' <> base64B now)
      in if BS.null rest then part else part <> go False rest

-- | Place raw RGBA pixels (@pxW x pxH@) into a cell box at @(row, col)@ via
-- the kitty protocol: delete the previous placement, transmit in base64
-- chunks, display scaled into @cols x rows@ cells. @q=2@ suppresses the OK
-- chatter a display action would otherwise send back.
kittyPlace :: (Int, Int) -> (Int, Int) -> (Int, Int) -> BS.ByteString -> Builder
kittyPlace pos box dim rgba = kittyPlacePayload pos box dim (KpRaw rgba)

-- | Like 'kittyPlace', carrying raw ('KpRaw'), zlib-compressed ('KpZlib'), or
-- out-of-band local ('KpLocal') pixel data.
kittyPlacePayload :: (Int, Int) -> (Int, Int) -> (Int, Int) -> KittyPayload -> Builder
kittyPlacePayload (row, col) (cols, rows) (pxW, pxH) payload =
  kittyGfxDeleteAll
    <> moveTo row col
    <> case payload of
         KpRaw bs -> emitChunks (hdr mempty) bs
         KpZlib zbs -> emitChunks (hdr (string7 ",o=z")) zbs
         KpLocal tc name ->
           apc (string7 "Ga=T,f=32,t=" <> char7 tc <> string7 ",i=1,q=2,s=" <> intDec pxW
                  <> string7 ",v=" <> intDec pxH
                  <> string7 ",c=" <> intDec cols <> string7 ",r=" <> intDec rows
                  <> char7 ';' <> base64B (TE.encodeUtf8 (T.pack name)))
  where
    hdr extra first m
      | first = string7 "Ga=T,f=32,i=1,q=2" <> extra
                  <> string7 ",s=" <> intDec pxW <> string7 ",v=" <> intDec pxH
                  <> string7 ",c=" <> intDec cols <> string7 ",r=" <> intDec rows
                  <> string7 ",m=" <> intDec m
      | otherwise = string7 "Gm=" <> intDec m

-- | Total pixels we are willing to transmit for one animation upload (all
-- frames together). Kitty stores every frame, so this bounds both the
-- encode/transmit cost and the terminal's storage; 'placeGfxIO' scales the
-- frames' common resolution down to fit (the terminal stretches the payload
-- into the same cell box, so a long animation just gets a little softer).
maxAnimGfxPixels :: Int
maxAnimGfxPixels = 4 * 1000 * 1000

-- | Place an animation via the kitty protocol (see 'kittyPlaceAnimPayload').
kittyPlaceAnim :: (Int, Int) -> (Int, Int) -> (Int, Int) -> [(BS.ByteString, Int)] -> Builder
kittyPlaceAnim pos box dim frames =
  kittyPlaceAnimPayload pos box dim [ (KpRaw bs, gap) | (bs, gap) <- frames ]

-- | Place an animation via the kitty protocol: transmit the root frame
-- exactly like 'kittyPlacePayload' (so it displays immediately), then send
-- every further frame with the animation-frame action (@a=f@) carrying its
-- per-frame gap, set the root frame's gap (it cannot be given at creation),
-- and hand the loop to the terminal (@s=3,v=1@ = run, loop forever). The
-- terminal then animates on its own, and the editor never ticks. Each frame
-- is full-canvas RGBA at the same resolution as the root, with @q=2@ keeping
-- the terminal quiet. Only emitted for terminals whitelisted as implementing
-- the animation actions ('Cmedit.Caps.supportsKittyAnim': real kitty); a
-- kitty-protocol terminal without them gets 'kittyClientAnimPayload'
-- instead, and even if one slipped through it would still show the root
-- frame.
kittyPlaceAnimPayload :: (Int, Int) -> (Int, Int) -> (Int, Int) -> [(KittyPayload, Int)] -> Builder
kittyPlaceAnimPayload _ _ _ [] = mempty
kittyPlaceAnimPayload pos box (pxW, pxH) ((root, rootGap) : rest) =
  kittyPlacePayload pos box (pxW, pxH) root
    <> mconcat [ frameB gap dat | (dat, gap) <- rest ]
    <> apc (string7 "Ga=a,i=1,q=2,r=1,z=" <> intDec (max 1 rootGap))
    <> apc (string7 "Ga=a,i=1,q=2,s=3,v=1")
  where
    frameB gap payload = case payload of
      KpRaw bs -> emitChunks (hdr mempty gap) bs
      KpZlib zbs -> emitChunks (hdr (string7 ",o=z") gap) zbs
      KpLocal tc name ->
        apc (string7 "Ga=f,i=1,f=32,t=" <> char7 tc <> string7 ",q=2,s=" <> intDec pxW
               <> string7 ",v=" <> intDec pxH <> string7 ",z=" <> intDec (max 1 gap)
               <> char7 ';' <> base64B (TE.encodeUtf8 (T.pack name)))
    hdr extra gap first m
      | first = string7 "Ga=f,i=1,f=32,q=2" <> extra
                  <> string7 ",s=" <> intDec pxW <> string7 ",v=" <> intDec pxH
                  <> string7 ",z=" <> intDec (max 1 gap) <> string7 ",m=" <> intDec m
      -- Continuation chunks of frame data carry only a=f, q and m.
      | otherwise = string7 "Ga=f,q=2,m=" <> intDec m

-- | Client-driven animation for terminals that speak the kitty graphics
-- protocol but not its animation extension (Ghostty, WezTerm, Konsole);
-- see 'kittyClientAnimPayload'.
kittyClientAnim :: (Int, Int) -> (Int, Int) -> (Int, Int) -> Int -> [BS.ByteString] -> Builder
kittyClientAnim pos box dim cur frames =
  kittyClientAnimPayload pos box dim cur (map KpRaw frames)

-- | Like 'kittyClientAnim', accepting per-frame 'KittyPayload's: delete
-- everything, transmit every frame once as its own image id (@a=t@, data
-- only, ids are 1-based frame numbers), then show the current frame. The
-- editor's animation tick thereafter swaps the visible placement with
-- 'kittySwapFrame', a few dozen bytes per step against the resident frame
-- data instead of a re-upload. Total transmission equals the native
-- animation upload, so the same 'maxAnimGfxPixels' budget applies.
kittyClientAnimPayload :: (Int, Int) -> (Int, Int) -> (Int, Int) -> Int -> [KittyPayload] -> Builder
kittyClientAnimPayload pos box (pxW, pxH) cur frames =
  kittyGfxDeleteAll
    <> mconcat [ transmitB i dat | (i, dat) <- zip [1 ..] frames ]
    <> kittySwapFrame pos box Nothing (cur + 1)
  where
    transmitB :: Int -> KittyPayload -> Builder
    transmitB i payload = case payload of
      KpRaw bs -> emitChunks (hdr mempty i) bs
      KpZlib zbs -> emitChunks (hdr (string7 ",o=z") i) zbs
      KpLocal tc name ->
        apc (string7 "Ga=t,f=32,t=" <> char7 tc <> string7 ",q=2,i=" <> intDec i
               <> string7 ",s=" <> intDec pxW <> string7 ",v=" <> intDec pxH
               <> char7 ';' <> base64B (TE.encodeUtf8 (T.pack name)))
    hdr extra i first m
      | first = string7 "Ga=t,f=32,q=2" <> extra <> string7 ",i=" <> intDec i
                  <> string7 ",s=" <> intDec pxW <> string7 ",v=" <> intDec pxH
                  <> string7 ",m=" <> intDec m
      | otherwise = string7 "Gm=" <> intDec m

-- | Swap which pre-uploaded frame is on screen: delete the previous frame's
-- placement (its pixel data stays resident) and place the new frame's image
-- id into the same cell box. Ids are the 1-based frame numbers from
-- 'kittyClientAnim'; @Nothing@ for the previous id on the first showing.
kittySwapFrame :: (Int, Int) -> (Int, Int) -> Maybe Int -> Int -> Builder
kittySwapFrame (row, col) (cols, rows) mprev cur =
  maybe mempty (\p -> apc (string7 "Ga=d,d=i,q=2,i=" <> intDec p)) mprev
    <> moveTo row col
    <> apc (string7 "Ga=p,q=2,i=" <> intDec cur
              <> string7 ",c=" <> intDec cols <> string7 ",r=" <> intDec rows)

-- | Upload an image under id @i@ without placing it (@a=t@): the PDF
-- fit-width layout uploads each band of a page once and then only moves its
-- placements ('kittyPlaceAt') as the view scrolls.
kittyTransmit :: Int -> (Int, Int) -> KittyPayload -> Builder
kittyTransmit i (pxW, pxH) payload = case payload of
  KpRaw bs -> emitChunks (hdr mempty) bs
  KpZlib zbs -> emitChunks (hdr (string7 ",o=z")) zbs
  KpLocal tc name ->
    apc (string7 "Ga=t,f=32,t=" <> char7 tc <> string7 ",q=2,i=" <> intDec i
           <> string7 ",s=" <> intDec pxW <> string7 ",v=" <> intDec pxH
           <> char7 ';' <> base64B (TE.encodeUtf8 (T.pack name)))
  where
    hdr extra first m
      | first = string7 "Ga=t,f=32,q=2,i=" <> intDec i <> extra
                  <> string7 ",s=" <> intDec pxW <> string7 ",v=" <> intDec pxH
                  <> string7 ",m=" <> intDec m
      | otherwise = string7 "Gm=" <> intDec m

-- | Place (or move: same image and placement id) the source rectangle
-- @(x, y, w, h)@ of uploaded image @i@ at cell @(row, col)@, offset @(ox,
-- oy)@ pixels into that cell, at its native size (no @c@/@r@: one image
-- pixel per screen pixel), on layer @z@. The cursor does not move (@C=1@).
kittyPlaceAt :: Int -> Int -> (Int, Int) -> (Int, Int) -> (Int, Int, Int, Int) -> Int -> Builder
kittyPlaceAt i p (row, col) (ox, oy) (x, y, w, h) z =
  moveTo row col
    <> apc (string7 "Ga=p,q=2,C=1,i=" <> intDec i <> string7 ",p=" <> intDec p
              <> string7 ",x=" <> intDec x <> string7 ",y=" <> intDec y
              <> string7 ",w=" <> intDec w <> string7 ",h=" <> intDec h
              <> string7 ",X=" <> intDec ox <> string7 ",Y=" <> intDec oy
              <> string7 ",z=" <> intDec z)

-- | Place (or move) uploaded image @i@ as placement @p@, scaled to fill the
-- cell box @(cols, rows)@ at cell @(row, col)@; the cursor does not move.
-- The folder view's tiles: one upload per icon or thumbnail, as many
-- placements of it as there are tiles showing it.
kittyPlaceCells :: Int -> Int -> (Int, Int) -> (Int, Int) -> Builder
kittyPlaceCells i p (row, col) (cols, rows) =
  moveTo row col
    <> apc (string7 "Ga=p,q=2,C=1,i=" <> intDec i <> string7 ",p=" <> intDec p
              <> string7 ",c=" <> intDec cols <> string7 ",r=" <> intDec rows)

-- | Like 'kittyPlaceCells', placed on layer @z@ (default layer is 0;
-- positive @z@ draws above tiles and terminal text).
kittyPlaceCellsZ :: Int -> Int -> (Int, Int) -> (Int, Int) -> Int -> Builder
kittyPlaceCellsZ i p (row, col) (cols, rows) z =
  moveTo row col
    <> apc (string7 "Ga=p,q=2,C=1,i=" <> intDec i <> string7 ",p=" <> intDec p
              <> string7 ",c=" <> intDec cols <> string7 ",r=" <> intDec rows
              <> string7 ",z=" <> intDec z)

-- | Like 'kittyPlaceAt', the source rectangle @(x, y, w, h)@ stretched over
-- a box of @cols x rows@ cells on layer @z@ (the terminal panel's pictures,
-- cropped to the visible rows).
kittyPlaceCellsCrop :: Int -> Int -> (Int, Int) -> (Int, Int) -> (Int, Int, Int, Int) -> Int -> Builder
kittyPlaceCellsCrop i p (row, col) (cols, rows) (x, y, w, h) z =
  moveTo row col
    <> apc (string7 "Ga=p,q=2,C=1,i=" <> intDec i <> string7 ",p=" <> intDec p
              <> string7 ",x=" <> intDec x <> string7 ",y=" <> intDec y
              <> string7 ",w=" <> intDec w <> string7 ",h=" <> intDec h
              <> string7 ",c=" <> intDec cols <> string7 ",r=" <> intDec rows
              <> string7 ",z=" <> intDec z)

-- | Remove placement @p@ of image @i@.
kittyDeletePlacement :: Int -> Int -> Builder
kittyDeletePlacement i p = apc (string7 "Ga=d,d=i,q=2,i=" <> intDec i <> string7 ",p=" <> intDec p)

-- | Remove image @i@'s placements, keeping its pixels resident.
kittyDeletePlacements :: Int -> Builder
kittyDeletePlacements i = apc (string7 "Ga=d,d=i,q=2,i=" <> intDec i)

-- | Remove image @i@ and free its pixels.
kittyDeleteImage :: Int -> Builder
kittyDeleteImage i = apc (string7 "Ga=d,d=I,q=2,i=" <> intDec i)

-- | Place raw RGBA pixels as a sixel graphic at @(row, col)@. The terminal
-- paints the pixels over that region at its own cell raster; the caller
-- chooses the pixel size to match the cell box ('gfxFit').
sixelPlace :: (Int, Int) -> (Int, Int) -> BS.ByteString -> Builder
sixelPlace (row, col) (pxW, pxH) rgba =
  moveTo row col <> sixelEncode pxW pxH rgba

------------------------------------------------------------------------------
-- Base64 (Builder over strict ByteString input)

base64B :: BS.ByteString -> Builder
base64B = byteString . base64Strict

-- | Base64 of a strict ByteString, as one strict ByteString written in place.
-- The previous Builder of one 'word8' per output byte allocated a closure
-- and a boxed byte for every character: a 1.4 MB placement was 1.9 million
-- of each, 20+ MB of live heap per frame and a peak RSS of 140 MB for one
-- PDF page. This allocates the output once.
base64Strict :: BS.ByteString -> BS.ByteString
base64Strict src
  | n == 0 = BS.empty
  | otherwise = BI.unsafeCreate outLen fill
  where
    n = BS.length src
    outLen = 4 * ((n + 2) `div` 3)
    tab = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/" :: String
    tabBS = BS.pack (map (fromIntegral . fromEnum) tab)
    at k = BU.unsafeIndex src k
    enc :: Int -> Word8
    enc i = BU.unsafeIndex tabBS (i .&. 63)
    fill p = go 0 0
      where
        go !i !o
          | i + 3 <= n = do
              let v = (fromIntegral (at i) `shiftL` 16) .|. (fromIntegral (at (i + 1)) `shiftL` 8)
                        .|. fromIntegral (at (i + 2)) :: Int
              pokeByteOff p o (enc (v `shiftR` 18))
              pokeByteOff p (o + 1) (enc (v `shiftR` 12))
              pokeByteOff p (o + 2) (enc (v `shiftR` 6))
              pokeByteOff p (o + 3) (enc v)
              go (i + 3) (o + 4)
          | i + 2 == n = do
              let v = (fromIntegral (at i) `shiftL` 16) .|. (fromIntegral (at (i + 1)) `shiftL` 8) :: Int
              pokeByteOff p o (enc (v `shiftR` 18))
              pokeByteOff p (o + 1) (enc (v `shiftR` 12))
              pokeByteOff p (o + 2) (enc (v `shiftR` 6))
              pokeByteOff p (o + 3) (61 :: Word8)
          | i + 1 == n = do
              let v = fromIntegral (at i) `shiftL` 16 :: Int
              pokeByteOff p o (enc (v `shiftR` 18))
              pokeByteOff p (o + 1) (enc (v `shiftR` 12))
              pokeByteOff p (o + 2) (61 :: Word8)
              pokeByteOff p (o + 3) (61 :: Word8)
          | otherwise = pure ()

------------------------------------------------------------------------------
-- Sixel

-- The fixed 6x7x6 RGB palette (252 registers): small enough for any sixel
-- terminal, dense enough that area-averaged photos read well.
sixelColors :: Int
sixelColors = 6 * 7 * 6

sixelIndex :: Word8 -> Word8 -> Word8 -> Int
sixelIndex r g b =
  let ri = (fromIntegral r * 5 + 127) `div` 255
      gi = (fromIntegral g * 6 + 127) `div` 255
      bi = (fromIntegral b * 5 + 127) `div` 255
  in (ri * 7 + gi) * 6 + bi

-- Palette entry i as 0-100 RGB percentages (the sixel colour space).
sixelRgb :: Int -> (Int, Int, Int)
sixelRgb i =
  let (rg, bi) = i `divMod` 6
      (ri, gi) = rg `divMod` 7
  in (ri * 100 `div` 5, gi * 100 `div` 6, bi * 100 `div` 5)

-- | Encode @w x h@ raw RGBA pixels as a complete sixel sequence (DCS .. ST).
-- Pixels with alpha < 128 are left unset; P2=1 keeps them transparent, so the
-- terminal background shows through exactly like the cell renderer's blanks.
sixelEncode :: Int -> Int -> BS.ByteString -> Builder
sixelEncode w h rgba =
  esc <> string7 "P0;1;0q"
    <> string7 "\"1;1;" <> intDec w <> char7 ';' <> intDec h
    <> palette
    <> bands 0
    <> esc <> char7 '\\'
  where
    -- Quantized colour index per pixel, -1 for transparent.
    idx :: UArray Int Int
    idx = runSTUArray $ do
      a <- newArray (0, max 0 (w * h - 1)) (-1)
      forM_ [0 .. w * h - 1] $ \p -> do
        let o = p * 4
        when (BS.index rgba (o + 3) >= 128) $
          writeArray a p (sixelIndex (BS.index rgba o)
                                     (BS.index rgba (o + 1))
                                     (BS.index rgba (o + 2)))
      pure a

    used :: UArray Int Bool
    used = runSTUArray $ do
      a <- newArray (0, sixelColors - 1) False
      forM_ [0 .. w * h - 1] $ \p -> do
        let c = idx ! p
        when (c >= 0) (writeArray a c True)
      pure a

    palette = mconcat
      [ char7 '#' <> intDec c <> string7 ";2;" <> intDec r <> char7 ';'
          <> intDec g <> char7 ';' <> intDec b
      | c <- [0 .. sixelColors - 1], used ! c
      , let (r, g, b) = sixelRgb c ]

    bands y0
      | y0 >= h = mempty
      | otherwise = band y0 <> (if y0 + 6 < h then char7 '-' else mempty) <> bands (y0 + 6)

    -- One 6-row band: per colour present in the band, a run-length-encoded
    -- bitmask row ('$' rewinds the band between colours).
    band y0 = runST $ do
      bits <- newBandBits (sixelColors * w - 1)
      seen <- newSeen (sixelColors - 1)
      forM_ [0 .. min 5 (h - 1 - y0)] $ \k ->
        forM_ [0 .. w - 1] $ \x -> do
          let c = idx ! ((y0 + k) * w + x)
          when (c >= 0) $ do
            old <- readArray bits (c * w + x)
            writeArray bits (c * w + x) (old .|. (1 `shiftL` k))
            writeArray seen c True
      let rowFor c = rle c 0 (-1) 0 mempty
          -- Run-length emit one colour's band row.
          rle c x lastB n acc
            | x >= w = pure (acc <> flush lastB n)
            | otherwise = do
                b <- readArray bits (c * w + x)
                let ch = fromIntegral b :: Int
                if ch == lastB
                  then rle c (x + 1) lastB (n + 1) acc
                  else rle c (x + 1) ch 1 (acc <> flush lastB n)
          flush b n
            | n <= 0 || b < 0 = mempty
            | n <= 3 = mconcat (replicate n (sixChar b))
            | otherwise = char7 '!' <> intDec n <> sixChar b
          sixChar b = word8 (fromIntegral (63 + b))
          loop c first acc
            | c >= sixelColors = pure acc
            | otherwise = do
                s <- readArray seen c
                if not s
                  then loop (c + 1) first acc
                  else do
                    row <- rowFor c
                    let sep = if first then mempty else char7 '$'
                    loop (c + 1) False (acc <> sep <> char7 '#' <> intDec c <> row)
      loop 0 True mempty

    newBandBits :: Int -> ST s (STUArray s Int Word8)
    newBandBits n = newArray (0, max 0 n) 0

    newSeen :: Int -> ST s (STUArray s Int Bool)
    newSeen n = newArray (0, max 0 n) False
