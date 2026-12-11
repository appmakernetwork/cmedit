{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Pictures inside the terminal panel's emulator: the image store, the
-- kitty graphics protocol's commands and payloads, and the geometry that
-- turns a placement into cells, half-block colours and pixel pieces.
--
-- Pure. "Cmedit.VtScreen" owns the store (in its cold state) and decides
-- where a placement goes; the renderer draws the half-block fallback
-- ('halfBlockAt'); the driver uploads the pixels of what is in view ('placePieces',
-- 'cropScale') to the real terminal as kitty images or sixels.
--
-- Two kinds of placement share the store. A kitty placement is a layer of
-- its own: text written over it does not remove it (the protocol's rule);
-- it goes with a delete command, a screen clear or the scrollback. A sixel
-- picture is painted into the cells: text or an erase over one of its cells
-- removes that cell of the picture ('vpErased'), as on a VT340 or xterm.
--
-- Bounds: one picture at most 'maxImgPixels'; the store keeps at most
-- 'maxStoreBytes' of pixels (the oldest pictures go first, with their
-- placements) and 'maxPlacements' placements; a chunked kitty transfer is
-- cut off at 'maxTransferBytes'.
module Cmedit.VtImage
  ( -- * The store
    VtImg(..)
  , VtPlace(..)
  , ImgStore(..)
  , Pending(..)
  , Gather
  , emptyGather
  , gatherAdd
  , gatherAll
  , emptyStore
  , storeHasSixel
  , addImage
  , addPlacement
  , deletePlaces
  , mapPlaces
  , imageByKid
  , imageByNum
  , maxImgPixels
  , maxImages
  , maxStoreBytes
  , maxPlacements
  , maxTransferBytes
    -- * Kitty graphics commands
  , KCmd(..)
  , parseKCmd
  , kittyReply
  , decodePayload
  , decodeRaw
    -- * Geometry
  , PlaceSpec(..)
  , placeBox
  , halfBlockAt
  , drawnPlaces
  , GfxPiece(..)
  , placePieces
  , cropScale
    -- * Helpers
  , base64Decode
  , packRGB
  ) where

import Control.Monad (forM_, when)
import Data.Array.Base (unsafeAt)
import Data.Array.Unboxed (UArray, bounds, listArray)
import Data.Bits (shiftL, shiftR, (.&.), (.|.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import Data.Char (isDigit)
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (foldl')
import Data.Word (Word8)
import Foreign.Ptr (Ptr)
import Foreign.Storable (pokeByteOff)

import Cmedit.Image (Image(..), decodeImage, sniffImage)
import Cmedit.Inflate (inflateDyn)

------------------------------------------------------------------------------
-- Bounds

-- | The most pictures kept at once (the oldest go first): the byte cap
-- alone would let a program keep millions of one-pixel pictures.
maxImages :: Int
maxImages = 1024

-- | The largest picture kept (width × height); 4096 × 4096.
maxImgPixels :: Int
maxImgPixels = 4096 * 4096

-- | Pixel bytes kept per terminal; the oldest pictures are dropped first.
maxStoreBytes :: Int
maxStoreBytes = 96 * 1048576

-- | Placements kept per terminal; the oldest are dropped first.
maxPlacements :: Int
maxPlacements = 1024

-- | The longest kitty transfer (its base64 payload, every chunk together).
maxTransferBytes :: Int
maxTransferBytes = 96 * 1048576

------------------------------------------------------------------------------
-- The store

-- | One picture: straight RGBA, row-major.
data VtImg = VtImg
  { viKey  :: !Int            -- ^ Unique in this emulator, never reused (the driver's upload key).
  , viKid  :: !Int            -- ^ Kitty image id; 0 for a sixel picture.
  , viNum  :: !Int            -- ^ Kitty image number (@I=@); 0 when none.
  , viW    :: !Int
  , viH    :: !Int
  , viRGBA :: !BS.ByteString  -- ^ A copy, never a slice of the child's output.
  }

-- | Where a picture shows: a box of cells anchored to a line.
data VtPlace = VtPlace
  { vpKey    :: !Int                   -- ^ Unique in this emulator.
  , vpImg    :: !Int                   -- ^ The picture's 'viKey'.
  , vpPid    :: !Int                   -- ^ Kitty placement id (@p=@); 0 when none.
  , vpAlt    :: !Bool                  -- ^ On the alternate screen.
  , vpLine   :: !Int                   -- ^ Top row: an absolute line on the primary screen ('Cmedit.VtScreen.vtFirstAbs'), a screen row on the alternate one.
  , vpCol    :: !Int
  , vpCols   :: !Int                   -- ^ The box, in cells.
  , vpRows   :: !Int
  , vpSrc    :: !(Int, Int, Int, Int)  -- ^ Source rectangle (x, y, w, h) in picture pixels.
  , vpOff    :: !(Int, Int)            -- ^ Offset of the picture into the first cell, in pixels (native size only).
  , vpScaled :: !Bool                  -- ^ Stretched over the box (kitty @c@/@r@), else one picture pixel per screen pixel at 'vpCell'.
  , vpCell   :: !(Int, Int)            -- ^ The cell size in pixels when it was placed.
  , vpZ      :: !Int
  , vpSixel  :: !Bool                  -- ^ A sixel picture: text over a cell removes that cell of it.
  , vpErased :: !IS.IntSet             -- ^ Box cells (@row * vpCols + col@) text has replaced.
  }

-- | A chunked kitty transfer in progress: the first chunk's command, the
-- decoded bytes so far, the base64 length taken, and the first error (the
-- rest of the transfer is then swallowed and the error is the answer).
data Pending = Pending !KCmd !Gather !Int !(Maybe String)

-- | Bytes arriving in small pieces, kept as blocks of 'gatherBlock': the
-- newest pieces (newest first) and their length, then the full blocks
-- (newest first). Each byte is copied once on the way into a block and
-- once at the end. Thousands of 3 KiB pinned pieces would cost a third
-- more than their size; merging pairs as they come (sizes doubling)
-- copies each byte log n times, and the copies, promoted while they
-- wait, sit in the old generation until a major collection (a 64 MiB
-- picture took the editor to 800 MB).
data Gather = Gather ![BS.ByteString] !Int ![BS.ByteString]

gatherBlock :: Int
gatherBlock = 1048576

emptyGather :: Gather
emptyGather = Gather [] 0 []

gatherAdd :: BS.ByteString -> Gather -> Gather
gatherAdd b (Gather small n blocks)
  | n' >= gatherBlock = let !blk = BS.concat (reverse (b : small)) in Gather [] 0 (blk : blocks)
  | otherwise = Gather (b : small) n' blocks
  where n' = n + BS.length b

gatherAll :: Gather -> BS.ByteString
gatherAll (Gather small _ blocks) = BS.concat (reverse blocks ++ reverse small)

data ImgStore = ImgStore
  { isImgs    :: !(IM.IntMap VtImg)   -- ^ By 'viKey' (so the oldest is the minimum).
  , isByKid   :: !(IM.IntMap Int)     -- ^ Kitty id to 'viKey'.
  , isPlaces  :: ![VtPlace]           -- ^ Newest first.
  , isNextKey :: !Int
  , isNextKid :: !Int                 -- ^ For pictures sent with a number only.
  , isBytes   :: !Int
  , isSixels  :: !Int                 -- ^ How many of 'isPlaces' are sixel pictures.
  , isPending :: !(Maybe Pending)
  }

emptyStore :: ImgStore
emptyStore = ImgStore IM.empty IM.empty [] 1 1 0 0 Nothing

-- | Are there sixel placements (whose cells text can erase)?
storeHasSixel :: ImgStore -> Bool
storeHasSixel st = isSixels st > 0

imageByKid :: Int -> ImgStore -> Maybe VtImg
imageByKid kid st = IM.lookup kid (isByKid st) >>= \k -> IM.lookup k (isImgs st)

-- | The newest picture with this number.
imageByNum :: Int -> ImgStore -> Maybe VtImg
imageByNum n st = case [ i | i <- IM.elems (isImgs st), viNum i == n ] of
  [] -> Nothing
  is -> Just (last is)

-- | Store a picture under kitty id @kid@ (0: a sixel picture; with a number
-- and no id, the next free id is given). A picture sent again under the same
-- id replaces the old one, whose placements go with it. Old pictures are
-- dropped while the store would be over 'maxStoreBytes'.
addImage :: Int -> Int -> Int -> Int -> BS.ByteString -> ImgStore -> (VtImg, ImgStore)
addImage kid0 num w h px st0 =
  let (kid, nextKid) | kid0 > 0 = (kid0, isNextKid st0)
                     | num > 0 = (freeKid (isNextKid st0), freeKid (isNextKid st0) + 1)
                     | otherwise = (0, isNextKid st0)
      freeKid k = if k > 0 && k < 2000000000 && IM.notMember k (isByKid st0) then k else freeKid' (k + 1)
      freeKid' k | k >= 2000000000 = freeKid' 1
                 | IM.member k (isByKid st0) = freeKid' (k + 1)
                 | otherwise = k
      st1 = case IM.lookup kid (isByKid st0) of
              Just old | kid > 0 -> removeImage old st0
              _ -> st0
      bytes = BS.length px
      st2 = evict bytes st1
      key = isNextKey st2
      img = VtImg key kid num w h px
      st3 = st2 { isImgs = IM.insert key img (isImgs st2)
                , isByKid = if kid > 0 then IM.insert kid key (isByKid st2) else isByKid st2
                , isNextKey = key + 1
                , isNextKid = nextKid
                , isBytes = isBytes st2 + bytes }
  in (img, st3)
  where
    evict need st
      | isBytes st + need <= maxStoreBytes && IM.size (isImgs st) < maxImages = st
      | otherwise = case IM.lookupMin (isImgs st) of
          Nothing -> st
          Just (k, _) -> evict need (removeImage k st)

-- | Drop a picture and its placements.
removeImage :: Int -> ImgStore -> ImgStore
removeImage key st = case IM.lookup key (isImgs st) of
  Nothing -> st
  Just img ->
    let (gone, kept) = partitionPl ((== key) . vpImg) (isPlaces st)
    in st { isImgs = IM.delete key (isImgs st)
          , isByKid = if viKid img > 0 && IM.lookup (viKid img) (isByKid st) == Just key
                        then IM.delete (viKid img) (isByKid st) else isByKid st
          , isPlaces = kept
          , isBytes = isBytes st - BS.length (viRGBA img)
          , isSixels = isSixels st - length (filter vpSixel gone) }

partitionPl :: (VtPlace -> Bool) -> [VtPlace] -> ([VtPlace], [VtPlace])
partitionPl p = foldr (\x (a, b) -> if p x then (x : a, b) else (a, x : b)) ([], [])

-- | Add a placement (its 'vpKey' is assigned here). A kitty placement with
-- the id of one the picture already has replaces it.
addPlacement :: VtPlace -> ImgStore -> ImgStore
addPlacement pl0 st =
  let pl = pl0 { vpKey = isNextKey st }
      same q = vpPid pl > 0 && vpImg q == vpImg pl && vpPid q == vpPid pl
      (gone, kept) = partitionPl same (isPlaces st)
      all1 = pl : kept
      (keep, over) = splitAt maxPlacements all1
      sixels = isSixels st - length (filter vpSixel gone) - length (filter vpSixel over)
               + (if vpSixel pl then 1 else 0)
      st1 = st { isPlaces = keep, isNextKey = isNextKey st + 1, isSixels = sixels }
  in forceList keep `seq` (if null gone && null over then st1 else gcSixel st1)

forceList :: [a] -> ()
forceList = foldr seq ()

-- | Delete the placements matching @p@. With @free@, pictures left without
-- a placement by this, and those in @alsoFree@ that have none, are dropped
-- too.
deletePlaces :: (VtPlace -> Bool) -> Bool -> [Int] -> ImgStore -> ImgStore
deletePlaces p free alsoFree st =
  let (gone, kept) = partitionPl p (isPlaces st)
      st1 = st { isPlaces = kept, isSixels = isSixels st - length (filter vpSixel gone) }
      touched = IS.toList (IS.fromList (map vpImg gone ++ alsoFree))
      used = IS.fromList (map vpImg kept)
      unused k = IS.notMember k used
  in gcSixel (if free then foldl' (\s k -> if unused k then removeImage k s else s) st1 touched else st1)

-- | Change every placement (a scroll, a resize); Nothing drops it.
mapPlaces :: (VtPlace -> Maybe VtPlace) -> ImgStore -> ImgStore
mapPlaces f st =
  let step pl (acc, n) = case f pl of
        Just q -> (q : acc, n)
        Nothing -> (acc, if vpSixel pl then n - 1 else n)
      (pls, six) = foldr step ([], isSixels st) (isPlaces st)
      st1 = st { isPlaces = pls, isSixels = six }
  in forceList pls `seq` (if six /= isSixels st then gcSixel st1 else st1)

-- | A sixel picture lives only as long as a placement shows it.
gcSixel :: ImgStore -> ImgStore
gcSixel st =
  let used = IS.fromList (map vpImg (isPlaces st))
      orphans = [ viKey i | i <- IM.elems (isImgs st), viKid i == 0, IS.notMember (viKey i) used ]
  in foldl' (flip removeImage) st orphans

------------------------------------------------------------------------------
-- Kitty graphics commands

-- | One @ESC _ G keys ; payload ESC \\@ command. Absent keys take the
-- protocol's defaults.
data KCmd = KCmd
  { kA   :: !Char, kQ :: !Int, kF :: !Int, kT :: !Char, kO :: !Char
  , kS   :: !Int, kV :: !Int, kI :: !Int, kN :: !Int, kP :: !Int, kM :: !Int
  , kX   :: !Int, kY :: !Int, kW :: !Int, kH :: !Int, kOX :: !Int, kOY :: !Int
  , kC   :: !Int, kR :: !Int, kCur :: !Int, kZ :: !Int, kD :: !Char, kU :: !Int
  , kPay :: !BS.ByteString
  } deriving (Show)

defaultKCmd :: KCmd
defaultKCmd = KCmd 't' 0 32 'd' '\0' 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 'a' 0 BS.empty

-- | Parse the body of an APC string that starts with @G@ (the @G@
-- excluded). Unknown keys are ignored; a malformed key is Nothing.
parseKCmd :: BS.ByteString -> Maybe KCmd
parseKCmd body =
  let (ctl, rest) = BC.break (== ';') body
      pay = BS.drop 1 rest
  in foldl' step (Just defaultKCmd { kPay = pay }) (filter (not . BS.null) (BC.split ',' ctl))
  where
    step Nothing _ = Nothing
    step (Just k) kv = case BC.uncons kv of
      Just (key, r) | Just ('=', v) <- BC.uncons r -> Just (setKey k key v)
      _ -> Nothing
    num v = case BC.uncons v of
      Just ('-', ds) | not (BS.null ds), BC.all isDigit ds -> Just (negate (digits ds))
      _ | not (BS.null v), BC.all isDigit v -> Just (digits v)
      _ -> Nothing
    digits = BC.foldl' (\a c -> min 4294967295 (a * 10 + fromEnum c - 48)) 0
    int v = maybe 0 id (num v)
    -- kitty's z is a signed 32-bit layer; it reaches the real terminal
    int32 = max (-2147483648) . min 2147483647
    chr v = maybe '\0' fst (BC.uncons v)
    setKey k key v = case key of
      'a' -> k { kA = chr v }; 'q' -> k { kQ = int v }; 'f' -> k { kF = int v }
      't' -> k { kT = chr v }; 'o' -> k { kO = chr v }; 's' -> k { kS = int v }
      'v' -> k { kV = int v }; 'i' -> k { kI = int v }; 'I' -> k { kN = int v }
      'p' -> k { kP = int v }; 'm' -> k { kM = int v }; 'x' -> k { kX = int v }
      'y' -> k { kY = int v }; 'w' -> k { kW = int v }; 'h' -> k { kH = int v }
      'X' -> k { kOX = int v }; 'Y' -> k { kOY = int v }; 'c' -> k { kC = int v }
      'r' -> k { kR = int v }; 'C' -> k { kCur = int v }; 'z' -> k { kZ = int32 (int v) }
      'd' -> k { kD = chr v }; 'U' -> k { kU = int v }
      _ -> k

-- | The reply to a command, as the protocol says: none when it named neither
-- an id nor a number, @q=1@ silences OK and @q=2@ everything.
kittyReply :: KCmd -> Int -> String -> Maybe BS.ByteString
kittyReply k kid msg
  | kI k == 0 && kN k == 0 = Nothing
  | kQ k >= 2 = Nothing
  | kQ k == 1 && msg == "OK" = Nothing
  | otherwise = Just $ BC.pack $
      "\ESC_G" ++ "i=" ++ show (if kid > 0 then kid else kI k)
      ++ (if kN k > 0 then ",I=" ++ show (kN k) else "")
      ++ (if kP k > 0 then ",p=" ++ show (kP k) else "")
      ++ ";" ++ msg ++ "\ESC\\"

-- | The picture a transmission carries: (width, height, RGBA). Only direct
-- transmission (@t=d@) is accepted: a file, temporary file or shared-memory
-- name would let a program in the panel make the editor read any path.
decodePayload :: KCmd -> BS.ByteString -> Either String (Int, Int, BS.ByteString)
decodePayload k b64
  | kT k /= 'd' = Left "EINVAL:unsupported transmission medium"
  | BS.length b64 > maxTransferBytes = Left "EFBIG:transfer too large"
  | otherwise = maybe (Left "EINVAL:bad base64 data") (decodeRaw k) (base64Decode b64)

-- | 'decodePayload' after the base64: a chunked transfer decodes each chunk
-- as it arrives (as kitty does: every chunk but the last is a multiple of
-- four characters, and a client may pad each one).
decodeRaw :: KCmd -> BS.ByteString -> Either String (Int, Int, BS.ByteString)
decodeRaw k raw = do
      when (BS.null raw) $ Left "ENODATA:no image data"
      let w = kS k; h = kV k
          rawSize bpp | w <= 0 || h <= 0 = Left "EINVAL:width and height are required"
                      | w > 65535 || h > 65535 || w * h > maxImgPixels = Left "EFBIG:image too large"
                      | otherwise = Right (w * h * bpp)
      dat <- case kO k of
        'z' -> do
          cap <- case kF k of
            100 -> Right maxTransferBytes
            24 -> rawSize 3
            _ -> rawSize 4
          either (const (Left "EINVAL:bad zlib data")) Right (inflateDyn raw 2 cap)
        '\0' -> Right raw
        _ -> Left "EINVAL:unknown compression"
      case kF k of
        32 -> do
          n <- rawSize 4
          if BS.length dat < n then Left "ENODATA:insufficient image data"
          else Right (w, h, if BS.length dat == n then dat else BS.copy (BS.take n dat))
        24 -> do
          n <- rawSize 3
          if BS.length dat < n then Left "ENODATA:insufficient image data"
          else Right (w, h, rgbToRgba (w * h) dat)
        100 -> case if sniffImage dat == Just "PNG" then decodeImage dat else Left "" of
          Left _ -> Left "EBADPNG:not a PNG image"
          Right img
            | imgW img * imgH img > maxImgPixels -> Left "EFBIG:image too large"
            | otherwise -> Right (imgW img, imgH img, arrBytes (imgPix img))
        _ -> Left "EINVAL:unknown format"

rgbToRgba :: Int -> BS.ByteString -> BS.ByteString
rgbToRgba n src = BI.unsafeCreate (n * 4) (\p -> go p 0)
  where
    go :: Ptr Word8 -> Int -> IO ()
    go p !i
      | i >= n = return ()
      | otherwise = do
          pokeByteOff p (4 * i) (BU.unsafeIndex src (3 * i))
          pokeByteOff p (4 * i + 1) (BU.unsafeIndex src (3 * i + 1))
          pokeByteOff p (4 * i + 2) (BU.unsafeIndex src (3 * i + 2))
          pokeByteOff p (4 * i + 3) (255 :: Word8)
          go p (i + 1)

arrBytes :: UArray Int Word8 -> BS.ByteString
arrBytes a =
  let (lo, hi) = bounds a
      n = hi - lo + 1
  in BI.unsafeCreate (max 0 n) (\p -> forM_ [0 .. n - 1] (\i -> pokeByteOff p i (a `unsafeAt` i)))

------------------------------------------------------------------------------
-- Geometry

-- | What a new placement asks for: the picture's size, the source rectangle
-- (0 width/height: to the picture's edge), offsets, cells (0: from the
-- size), and the cell size in pixels.
data PlaceSpec = PlaceSpec
  { psImgW :: !Int, psImgH :: !Int
  , psSrc  :: !(Int, Int, Int, Int)
  , psOff  :: !(Int, Int)
  , psBox  :: !(Int, Int)        -- ^ Requested (cols, rows); 0 for unset.
  , psCell :: !(Int, Int)
  }

-- | The source rectangle (clamped to the picture), offsets (clamped to the
-- cell), the box in cells, and whether the picture is stretched over it.
-- Nothing when nothing of the picture is left to show.
placeBox :: PlaceSpec -> Maybe ((Int, Int, Int, Int), (Int, Int), (Int, Int), Bool)
placeBox ps
  | sw <= 0 || sh <= 0 = Nothing
  | otherwise = Just ((sx, sy, sw, sh), (ox, oy), (cols, rows), scaled)
  where
    (x0, y0, w0, h0) = psSrc ps
    iw = psImgW ps; ih = psImgH ps
    sx = max 0 (min iw x0); sy = max 0 (min ih y0)
    sw = if w0 <= 0 then iw - sx else min (iw - sx) w0
    sh = if h0 <= 0 then ih - sy else min (ih - sy) h0
    (cw, ch) = psCell ps
    (rc, rr) = psBox ps
    scaled = rc > 0 || rr > 0
    (ox, oy) = if scaled then (0, 0)
               else (max 0 (min (cw - 1) (fst (psOff ps))), max 0 (min (ch - 1) (snd (psOff ps))))
    ceilDiv a b = (a + b - 1) `div` max 1 b
    (cols, rows)
      | rc > 0 && rr > 0 = (min 1000 rc, min 1000 rr)
      | rc > 0 = (min 1000 rc, clampC (ceilDiv (rc * cw * sh) (max 1 (sw * ch))))
      | rr > 0 = (clampC (ceilDiv (rr * ch * sw) (max 1 (sh * cw))), min 1000 rr)
      | otherwise = (clampC (ceilDiv (ox + sw) cw), clampC (ceilDiv (oy + sh) ch))
    clampC = max 1 . min 1000

-- | Of the placements in view (row in the grid, oldest first, as
-- "Cmedit.VtScreen.vtViewPlaces" gives them), the ones to draw: the newest
-- until their cells in a @rows x cols@ grid add up to twice the grid's,
-- oldest first again. The older ones would mostly lie under them, and
-- without the cut a program's thousand full-screen placements would cost
-- every frame a thousand pictures (half-blocks, or sixels repainted).
drawnPlaces :: (Int, Int) -> [(Int, VtPlace)] -> [(Int, VtPlace)]
drawnPlaces (gRows, gCols) vs = reverse (go 0 (reverse vs))
  where
    budget = 2 * max 1 gRows * max 1 gCols
    go _ [] = []
    go used ((vt, pl) : rest)
      | used >= budget = []
      | otherwise = (vt, pl) : go (used + inGrid vt pl) rest
    inGrid vt pl = max 0 (min (vt + vpRows pl) gRows - max 0 vt)
                   * max 0 (min (vpCol pl + vpCols pl) gCols - max 0 (vpCol pl))

-- | The half-block colours of cell @(i, j)@ of a placement's box: its top
-- and bottom halves, @0xRRGGBB@ or -1 for transparent. Worked out per
-- cell as it is drawn (at most nine samples a half), never kept: a box can
-- be 1000 x 1000 cells, and there can be 'maxPlacements' of them.
halfBlockAt :: VtImg -> VtPlace -> Int -> Int -> (Int, Int)
halfBlockAt img pl i j = (half 0, half 1)
  where
    (sx, sy, sw, sh) = vpSrc pl
    (ox, oy) = vpOff pl
    (cw, ch) = vpCell pl
    cols = vpCols pl
    rows = vpRows pl
    scaled = vpScaled pl
    px = viRGBA img
    iw = viW img
    -- the picture's pixel range the cell column / half row covers
    -- (stretched over more cells than it has pixels, a cell still takes
    -- the one pixel it falls in)
    (xa, xb) | scaled = let a = sx + i * sw `div` cols in (a, max (a + 1) (sx + (i + 1) * sw `div` cols))
             | otherwise = (sx + max 0 (i * cw - ox), sx + min sw ((i + 1) * cw - ox))
    yr h | scaled = let rr = 2 * rows; a = sy + (2 * j + h) * sh `div` rr
                    in (a, max (a + 1) (sy + (2 * j + h + 1) * sh `div` rr))
         | otherwise = (sy + max 0 (j * ch + h * ch `div` 2 - oy), sy + min sh (j * ch + (h + 1) * ch `div` 2 - oy))
    xs = samples xa xb
    half h =
      let (ya, yb) = yr h
          ys = samples ya yb
          pts = [ (x, y) | y <- ys, x <- xs ]
          opaque = [ (r, g, b) | (x, y) <- pts, let o = 4 * (y * iw + x)
                               , o >= 0, o + 3 < BS.length px
                               , BU.unsafeIndex px (o + 3) >= 128
                               , let r = BU.unsafeIndex px o; g = BU.unsafeIndex px (o + 1); b = BU.unsafeIndex px (o + 2) ]
          n = length opaque
      in if null pts || 2 * n < length pts then -1
         else let sm f = sum (map f opaque) `div` n
              in packRGB (sm (\(r, _, _) -> fromIntegral r)) (sm (\(_, g, _) -> fromIntegral g)) (sm (\(_, _, b) -> fromIntegral b))
    samples a b
      | b <= a = []
      | b - a <= 3 = [a .. b - 1]
      | otherwise = [ a + (b - a) * k `div` 6 | k <- [1, 3, 5] ]

packRGB :: Int -> Int -> Int -> Int
packRGB r g b = (r `shiftL` 16) .|. (g `shiftL` 8) .|. b

-- | A rectangle of a placement in view, for the real terminal: its top-left
-- cell in the grid, its size in cells, the picture's source rectangle, and
-- where that lands in the rectangle's pixels (offset into the first cell,
-- and size). 'gpNative' when one picture pixel is one screen pixel.
data GfxPiece = GfxPiece
  { gpRow    :: !Int
  , gpCol    :: !Int
  , gpCols   :: !Int
  , gpRows   :: !Int
  , gpSrc    :: !(Int, Int, Int, Int)
  , gpOff    :: !(Int, Int)
  , gpDst    :: !(Int, Int)
  , gpNative :: !Bool
  } deriving (Eq, Ord, Show)

-- | The rectangles of a placement whose top row is at grid row @top@ that
-- fall inside a @gRows@ × @gCols@ grid, at the current cell size: the cells
-- text has replaced are left out, so a sixel picture with a line typed over
-- it comes in several rectangles.
placePieces :: (Int, Int) -> (Int, Int) -> Int -> VtPlace -> [GfxPiece]
placePieces (cw, ch) (gRows, gCols) top pl
  | r0 >= r1 || c0 >= c1 || cw <= 0 || ch <= 0 = []
  | otherwise = concatMap piece (rects runs)
  where
    cols = vpCols pl; rows = vpRows pl
    r0 = max 0 (negate top); r1 = min rows (gRows - top)
    c0 = 0; c1 = min cols (gCols - vpCol pl)
    erased = vpErased pl
    runs = [ (j, rowRuns j) | j <- [r0 .. r1 - 1] ]
    rowRuns j
      | IS.null erased = [(c0, c1)]
      | otherwise = spans [ i | i <- [c0 .. c1 - 1], IS.notMember (j * cols + i) erased ]
    spans [] = []
    spans (x : xs) = let (run, rest) = go x xs in run : spans rest
      where go s ys = let k = length (takeWhile id (zipWith (==) ys [s + 1 ..]))
                      in ((s, s + k + 1), drop k ys)
    -- merge rows with the same runs into rectangles
    rects rs = case rs of
      [] -> []
      ((j, sp) : rest) ->
        let same = takeWhile (\(_, sp') -> sp' == sp) rest
            n = 1 + length same
        in [ (j, n, a, b) | (a, b) <- sp ] ++ rects (drop (n - 1) rest)
    (sx, sy, sw, sh) = vpSrc pl
    (ox, oy) = vpOff pl
    (cw0, ch0) = vpCell pl
    clampI lo hi v = max lo (min hi v)
    piece (j, n, a, b)
      | vpScaled pl =
          let xa = sx + a * sw `div` cols; xb = sx + b * sw `div` cols
              ya = sy + j * sh `div` rows; yb = sy + (j + n) * sh `div` rows
          in [ GfxPiece (top + j) (vpCol pl + a) (b - a) n (xa, ya, xb - xa, yb - ya) (0, 0)
                     ((b - a) * cw, n * ch) False | xb > xa, yb > ya ]
      | otherwise =
          let ex i = clampI 0 sw (i * cw0 - ox)
              ey k = clampI 0 sh (k * ch0 - oy)
              xa = ex a; xb = ex b; ya = ey j; yb = ey (j + n)
              same = (cw, ch) == (cw0, ch0)
              offX = if a == 0 then ox else 0
              offY = if j == 0 then oy else 0
              dw = (xb - xa) * cw `div` max 1 cw0
              dh = (yb - ya) * ch `div` max 1 ch0
          in [ GfxPiece (top + j) (vpCol pl + a) (b - a) n (sx + xa, sy + ya, xb - xa, yb - ya)
                     (offX * cw `div` max 1 cw0, offY * ch `div` max 1 ch0)
                     (if same then (xb - xa, yb - ya) else (dw, dh)) same
             | xb > xa, yb > ya ]

-- | A piece's pixels for a terminal that takes them whole (sixel): the
-- rectangle's cells at @(cw, ch)@ each, transparent where the picture does
-- not reach, the source scaled (nearest) to the piece's size.
cropScale :: VtImg -> GfxPiece -> (Int, Int) -> BS.ByteString
cropScale img pc (cw, ch) = BI.unsafeCreate (tw * th * 4) $ \p -> do
  forM_ [0 .. tw * th * 4 - 1] $ \i -> pokeByteOff p i (0 :: Word8)
  forM_ [0 .. dh - 1] $ \y -> do
    let ty = oy + y
    when (ty >= 0 && ty < th) $ do
      let syy = sy + (y * sh) `div` max 1 dh
      forM_ [0 .. dw - 1] $ \x -> do
        let tx = ox + x
        when (tx >= 0 && tx < tw) $ do
          let sxx = sx + (x * sw) `div` max 1 dw
              s = 4 * (syy * iw + sxx)
              d = 4 * (ty * tw + tx)
          forM_ [0 .. 3] $ \c -> pokeByteOff p (d + c) (BU.unsafeIndex px (s + c))
  where
    tw = gpCols pc * cw
    th = gpRows pc * ch
    (sx, sy, sw, sh) = gpSrc pc
    (ox, oy) = gpOff pc
    (dw, dh) = gpDst pc
    iw = viW img
    px = viRGBA img

------------------------------------------------------------------------------
-- Base64

-- | Standard base64, padding ignored wherever it is; Nothing for any other
-- byte or a dangling sixth bit group. Two scans to check and size, then one
-- pass into the result: no intermediate lists (OSC 52 may carry 1 MiB).
base64Decode :: BS.ByteString -> Maybe BS.ByteString
base64Decode src
  | not (BS.all (== 0x3d) pad) = Nothing
  | n `rem` 4 == 1 = Nothing
  | BS.any (\c -> BU.unsafeIndex b64Table (fromIntegral c) == 0xff) body = Nothing
  | otherwise = Just (BI.unsafeCreate outLen (\p -> fill p 0 0))
  where
    -- padding only at the end
    body = BS.takeWhile (/= 0x3d) src
    pad = BS.drop (BS.length body) src
    n = BS.length body
    full = n `quot` 4
    outLen = n * 3 `quot` 4
    v :: Int -> Int
    v i = fromIntegral (BU.unsafeIndex b64Table (fromIntegral (BU.unsafeIndex body i)))
    -- four characters to three bytes at a time, then the 2 or 3 left over
    fill :: Ptr Word8 -> Int -> Int -> IO ()
    fill !p !q !o
      | q < full = do
          let i = 4 * q
              w = (v i `shiftL` 18) .|. (v (i + 1) `shiftL` 12) .|. (v (i + 2) `shiftL` 6) .|. v (i + 3)
          pokeByteOff p o (fromIntegral (w `shiftR` 16) :: Word8)
          pokeByteOff p (o + 1) (fromIntegral (w `shiftR` 8) :: Word8)
          pokeByteOff p (o + 2) (fromIntegral w :: Word8)
          fill p (q + 1) (o + 3)
      | otherwise = do
          let i = 4 * full
              left = n - i
              w = (v i `shiftL` 18) .|. (v (i + 1) `shiftL` 12) .|. (if left == 3 then v (i + 2) `shiftL` 6 else 0)
          when (left >= 2) $ pokeByteOff p o (fromIntegral (w `shiftR` 16) :: Word8)
          when (left == 3) $ pokeByteOff p (o + 1) (fromIntegral (w `shiftR` 8) :: Word8)

-- | Each byte's six bits, 0xff for a byte that is not base64.
b64Table :: BS.ByteString
b64Table = BS.pack (map val [0 .. 255 :: Int])
  where
    val c | c >= 0x41 && c <= 0x5a = fromIntegral (c - 0x41)
          | c >= 0x61 && c <= 0x7a = fromIntegral (c - 0x47)
          | c >= 0x30 && c <= 0x39 = fromIntegral (c + 4)
          | c == 0x2b = 62
          | c == 0x2f = 63
          | otherwise = 0xff
{-# NOINLINE b64Table #-}
