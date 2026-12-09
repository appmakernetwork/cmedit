{-# LANGUAGE BangPatterns #-}
-- | TrueType hinting: the bytecode interpreter, run the way FreeType's
-- default (v40) interpreter runs it, and only in y.
--
-- A hinted glyph here is the font's own outline with its points moved
-- vertically by the font's instructions at one pixel size. "Cmedit.FontTT"
-- hands this module the raw tables; "Cmedit.Raster" asks for a hinted outline
-- when a glyph is drawn upright and small (see 'Cmedit.Scene.GlyphHint').
--
-- Decisions that carry weight here:
--
-- * __Vertical only, as FreeType's v40 interpreter and DirectWrite do.__
--   Every move along x is ignored (x stays the unhinted outline exactly, so
--   advances, kerning and layout never change); y moves are applied until
--   @IUP@ has run in both directions, and blocked after it. @DELTAP@ and
--   @SHPIX@ move a point in y only if it was already touched in y (or the
--   glyph is a composite whose freedom vector has a y part), which is
--   FreeType's guard against fonts written for x-direction ClearType. The
--   interpreter answers @GETINFO@ as FreeType v40 does for grey rendering.
--
-- * __Lenient as FreeType is, fatal where FreeType is fatal.__ A bad point,
--   zone or cvt reference skips its instruction; a stack underflow reads 0.
--   An unknown opcode, a division by zero, a stack overflow, a call too
--   deep, a jump out of the program or running out of fuel stops the
--   program: in @fpgm@ or @prep@ that turns hinting off for the size (the
--   glyph is drawn unhinted); in a glyph program the points stay where the
--   program left them, which is what FreeType draws.
--
-- * __Pure and bounded.__ Every program runs in 'ST' on fuel
--   ('maxInstructions'), with the call depth, the stack, the twilight zone,
--   the storage area and function numbers capped whatever @maxp@ claims,
--   and every array access bounds-checked. Nothing throws.
--
-- * __Per size, per glyph, nothing shared.__ 'hintSize' runs @fpgm@ and
--   @prep@ once and keeps the result (cvt, storage, twilight zone, graphics
--   state, functions); each glyph program starts from a copy of it. FreeType
--   lets one glyph's writes to the storage area or cvt leak into the next;
--   here they do not, so a glyph's outline never depends on draw order.
--
-- Points are 26.6 fixed point ('Int', 64 per pixel), vectors 2.14, as in the
-- specification; the arithmetic follows FreeType's (rounded 'mulDiv', the
-- rounding of the projections) so the same font lands on the same pixels.
module Cmedit.FontHint
  ( -- * Glyph records (shared with "Cmedit.FontTT")
    Contour
  , simpleGlyph
    -- * Hinting
  , HintTables(..)
  , Hinter
  , mkHinter
  , hintSize
  , maxHintPpem
  , maxInstructions
  ) where

import Control.Monad (forM_, when, unless, foldM)
import Control.Monad.ST (ST, runST)
import Data.Array.ST (STUArray, newArray, readArray, writeArray, getBounds)
import Data.Array.Unboxed (UArray, listArray, bounds, (!))
import qualified Data.Array.Unboxed as U
import Data.Array.MArray (freeze)
import Data.Bits (testBit, shiftR, shiftL, (.&.), (.|.), complement, xor)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Unsafe as BU
import qualified Data.IntMap.Strict as IM
import Data.Int (Int32, Int16)
import Data.Word (Word32)
import Data.Bits (finiteBitSize, countLeadingZeros)
import Data.STRef (STRef, newSTRef, readSTRef, writeSTRef, modifySTRef')

import Cmedit.FontCore (u8, u16, i16, f2dot14)

------------------------------------------------------------------------------
-- Glyph records

-- | A contour of a TrueType glyph: @(x, y, on-curve)@ in font units.
type Contour = [(Double, Double, Bool)]

-- | Decode a simple glyph's contours (@nC@ contours, the record's first
-- field).
simpleGlyph :: BS.ByteString -> Int -> [Contour]
simpleGlyph gb nC = case decodeSimple gb nC of
  Nothing -> []
  Just (ends, pts, _) -> splitContours ends pts

-- The contour ends, the points and the instructions of a simple glyph.
decodeSimple :: BS.ByteString -> Int -> Maybe ([Int], [(Double, Double, Bool)], BS.ByteString)
decodeSimple gb nC
  | nC == 0 = Just ([], [], BS.empty)
  | not ok = Nothing
  | otherwise = Just (ends, pts, BS.take instrLen (BS.drop (12 + 2 * nC) gb))
  where
    len = BS.length gb
    ends = [ u16 gb (10 + 2 * i) | i <- [0 .. nC - 1] ]
    nPts = last ends + 1
    ok = 10 + 2 * nC <= len && and (zipWith (<) ends (tail ends)) && nPts <= 65536
    instrLen = u16 gb (10 + 2 * nC)
    flagStart = 12 + 2 * nC + instrLen
    (flags, xStart) = readFlags flagStart nPts
    (xs, yStart) = readCoords xStart flags 1 4
    (ys, _) = readCoords yStart flags 2 5
    pts = zip3 (map fromIntegral xs) (map fromIntegral ys) (map (`testBit` 0) flags)

    readFlags :: Int -> Int -> ([Int], Int)
    readFlags off0 n0 = goF off0 n0 []
      where
        goF off n acc
          | n <= 0 = (reverse acc, off)
          | off >= len = (reverse acc ++ replicate n 1, off)   -- truncated: pad on-curve
          | otherwise =
              let f = u8 gb off
              in if testBit f 3
                   then let r = min n (1 + u8 gb (off + 1))
                        in goF (off + 2) (n - r) (replicate r f ++ acc)
                   else goF (off + 1) (n - 1) (f : acc)

    readCoords :: Int -> [Int] -> Int -> Int -> ([Int], Int)
    readCoords off0 fs shortBit sameBit = goC off0 0 fs []
      where
        goC off !v [] acc = v `seq` (reverse acc, off)
        goC off !v (f : rest) acc
          | testBit f shortBit =
              let d = u8 gb off
                  v' = if testBit f sameBit then v + d else v - d
              in goC (off + 1) v' rest (v' : acc)
          | testBit f sameBit = goC off v rest (v : acc)
          | otherwise = let v' = v + i16 gb off in goC (off + 2) v' rest (v' : acc)

splitContours :: [Int] -> [a] -> [[a]]
splitContours es ps = goS 0 es ps
  where
    goS _ [] _ = []
    goS start (e : more) rest =
      let (c, rest') = splitAt (e - start + 1) rest
      in c : goS (e + 1) more rest'

------------------------------------------------------------------------------
-- The face

-- | What the interpreter needs from a TrueType face.
data HintTables = HintTables
  { htGlyph     :: Int -> BS.ByteString   -- ^ A glyph's @glyf@ record (empty when blank).
  , htUpem      :: !Int
  , htFpgm      :: BS.ByteString
  , htPrep      :: BS.ByteString
  , htCvt       :: BS.ByteString
  , htMaxp      :: BS.ByteString
  , htAdvance   :: Int -> Int             -- ^ @hmtx@ advance, font units.
  , htLsb       :: Int -> Int             -- ^ @hmtx@ left side bearing.
  , htVMetrics  :: Int -> Int -> (Int, Int)
    -- ^ A glyph's top side bearing and advance height, given its @yMax@:
    --   @vmtx@, else FreeType's stand-in from @OS/2@ (or @hhea@). They place
    --   the vertical phantom points.
  , htHeadFlags :: !Int                   -- ^ @head@ flags (bit 3: integer ppem).
  }

-- | A face that has instructions to run.
newtype Hinter = Hinter HintTables

-- | 'Nothing' for a face with no instructions at all (no @fpgm@, no @prep@
-- and @maxSizeOfInstructions@ 0): such a face is drawn unhinted (FreeType
-- would autohint it; we do not).
mkHinter :: HintTables -> Maybe Hinter
mkHinter t
  | BS.null (htFpgm t) && BS.null (htPrep t) && u16 (htMaxp t) 26 == 0 = Nothing
  | otherwise = Just (Hinter t)

-- | Hinting stops above this size: past it, a move of at most half a pixel
-- is invisible, and the interpreter's time is not.
maxHintPpem :: Double
maxHintPpem = 96

-- | Fuel: instructions one program may execute (fpgm, prep, or one glyph
-- with its components).
maxInstructions :: Int
maxInstructions = 1000000

maxCallDepth, maxStack, maxTwilight, maxStorage, maxFunctions :: Int
maxCallDepth = 64
maxStack = 4096
maxTwilight = 4096
maxStorage = 65536
maxFunctions = 65536

maxCompositeDepth, maxGlyphPoints, maxComponents :: Int
maxCompositeDepth = 10
maxGlyphPoints = 200000
maxComponents = 1024

-- | The face at a size, given in pixels per font unit across and down
-- (both positive). 'Nothing' when the size is out of range ('maxHintPpem')
-- or the font's @fpgm@ or @prep@ fails or turns hinting off; then the
-- returned function gives a glyph's hinted contours, or 'Nothing' for a
-- glyph that should be drawn as it is.
hintSize :: Hinter -> Double -> Double -> Maybe (Int -> Maybe [Contour])
hintSize (Hinter t) sx sy
  | not (ok sx && ok sy) = Nothing
  | ppemY > maxHintPpem || ppemX > maxHintPpem * 4 || ppemY < 2 = Nothing
  | otherwise = case prepared of
      Nothing -> Nothing
      Just sz
        | szCtl sz .&. 1 /= 0 -> Nothing         -- prep turned glyph hinting off
        | otherwise -> Just (\g -> runST (hintGlyph t sz g))
  where
    ok v = not (isNaN v || isInfinite v) && v > 0
    upem = fromIntegral (htUpem t) :: Double
    ppemX = sx * upem
    ppemY = sy * upem
    prepared = runST (prepare t sx sy)

------------------------------------------------------------------------------
-- Graphics state and machine registers, kept in one unboxed array

rPvX, rPvY, rFvX, rFvY, rDvX, rDvY, rRp0, rRp1, rRp2, rZp0, rZp1, rZp2, rLoop,
  rMinDist, rRound, rPeriod, rPhase, rThresh, rAutoFlip, rCutIn, rSwCutIn,
  rSwValue, rDeltaBase, rDeltaShift, rInstCtl, rFdotP, rIupX, rIupY, rSp,
  rFuel, rComposite, rRange, nRegs :: Int
rPvX = 0; rPvY = 1; rFvX = 2; rFvY = 3; rDvX = 4; rDvY = 5
rRp0 = 6; rRp1 = 7; rRp2 = 8; rZp0 = 9; rZp1 = 10; rZp2 = 11; rLoop = 12
rMinDist = 13; rRound = 14; rPeriod = 15; rPhase = 16; rThresh = 17
rAutoFlip = 18; rCutIn = 19; rSwCutIn = 20; rSwValue = 21; rDeltaBase = 22
rDeltaShift = 23; rInstCtl = 24; rFdotP = 25; rIupX = 26; rIupY = 27
rSp = 28; rFuel = 29; rComposite = 30; rRange = 31; nRegs = 32

-- Rounding states.
rdHalf, rdGrid, rdDouble, rdDown, rdUp, rdOff, rdSuper, rdSuper45 :: Int
rdHalf = 0; rdGrid = 1; rdDouble = 2; rdDown = 3; rdUp = 4; rdOff = 5; rdSuper = 6; rdSuper45 = 7

-- Code ranges (INSTCTRL is honoured only in prep; FDEF/IDEF not in glyphs).
rangeFpgm, rangePrep, rangeGlyph :: Int
rangeFpgm = 0; rangePrep = 1; rangeGlyph = 2

-- The graphics state every program starts from before prep has run.
defaultGS :: [(Int, Int)]
defaultGS =
  [ (rPvX, 0x4000), (rPvY, 0), (rFvX, 0x4000), (rFvY, 0), (rDvX, 0x4000), (rDvY, 0)
  , (rRp0, 0), (rRp1, 0), (rRp2, 0), (rZp0, 1), (rZp1, 1), (rZp2, 1), (rLoop, 1)
  , (rMinDist, 64), (rRound, rdGrid), (rPeriod, 64), (rPhase, 0), (rThresh, 32)
  , (rAutoFlip, 1), (rCutIn, 68), (rSwCutIn, 0), (rSwValue, 0)
  , (rDeltaBase, 9), (rDeltaShift, 3), (rInstCtl, 0), (rFdotP, 0x4000) ]

------------------------------------------------------------------------------
-- Zones

data Zone s = Zone
  { zN     :: !Int
  , zCurX  :: !(STUArray s Int Int)
  , zCurY  :: !(STUArray s Int Int)
  , zOrgX  :: !(STUArray s Int Int)
  , zOrgY  :: !(STUArray s Int Int)
  , zOrusX :: !(STUArray s Int Double)   -- unscaled originals ('zOrusScale' per unit)
  , zOrusY :: !(STUArray s Int Double)
  , zTouch :: !(STUArray s Int Int)      -- bit 0: x, bit 1: y
  , zOn    :: !(STUArray s Int Bool)
  , zEnds  :: !(UArray Int Int)          -- contour ends (glyph zone)
  }

newZone :: Int -> UArray Int Int -> ST s (Zone s)
newZone n ends = do
  let m = max 1 n
  Zone n <$> newArray (0, m - 1) 0 <*> newArray (0, m - 1) 0 <*> newArray (0, m - 1) 0
         <*> newArray (0, m - 1) 0 <*> newArray (0, m - 1) 0 <*> newArray (0, m - 1) 0
         <*> newArray (0, m - 1) 0 <*> newArray (0, m - 1) True <*> pure ends

------------------------------------------------------------------------------
-- The machine

data Ex s = Ex
  { exR       :: !(STUArray s Int Int)
  , exStack   :: !(STUArray s Int Int)
  , exCvt     :: !(STUArray s Int Int)
  , exNCvt    :: !Int
  , exStore   :: !(STUArray s Int Int)
  , exNStore  :: !Int
  , exFuncs   :: !(STRef s (IM.IntMap BS.ByteString))
  , exIdefs   :: !(STRef s (IM.IntMap BS.ByteString))
  , exTwi     :: !(Zone s)
  , exGlyph   :: !(STRef s (Zone s))
  , exPpemX   :: !Int
  , exPpemY   :: !Int
  , exScale   :: !Int        -- 16.16: font units to 26.6 on the larger axis (cvt, SSW, WCVTF)
  , exOrusX   :: !(STRef s Int)   -- 16.16 orus scale across; 0: the orus are 26.6 already (composites)
  , exOrusY   :: !(STRef s Int)
  }

rd :: Ex s -> Int -> ST s Int
rd ex = readArray (exR ex)
{-# INLINE rd #-}
wr :: Ex s -> Int -> Int -> ST s ()
wr ex = writeArray (exR ex)
{-# INLINE wr #-}

push :: Ex s -> Int -> ST s Bool
push ex v = do
  sp <- rd ex rSp
  if sp >= maxStack then return False else do
    writeArray (exStack ex) sp (wrap32 v)
    wr ex rSp (sp + 1)
    return True

-- An empty stack reads 0 (FreeType's non-pedantic underflow).
pop :: Ex s -> ST s Int
pop ex = do
  sp <- rd ex rSp
  if sp <= 0 then return 0 else do
    wr ex rSp (sp - 1)
    readArray (exStack ex) (sp - 1)

-- The low 16 bits, sign-extended (SPVFS, SFVFS).
low16 :: Int -> Int
low16 v = fromIntegral (fromIntegral v :: Int16)

wrap32 :: Int -> Int
wrap32 v = fromIntegral (fromIntegral v :: Int32)
{-# INLINE wrap32 #-}

zoneOf :: Ex s -> Int -> ST s (Zone s)
zoneOf ex z = if z == 0 then return (exTwi ex) else readSTRef (exGlyph ex)

zp :: Ex s -> Int -> ST s (Zone s)
zp ex r = rd ex r >>= zoneOf ex

inZone :: Zone s -> Int -> Bool
inZone z p = p >= 0 && p < zN z
{-# INLINE inZone #-}

------------------------------------------------------------------------------
-- Fixed-point arithmetic (FreeType's)

mulDiv :: Int -> Int -> Int -> Int
mulDiv a b c
  | c == 0 = if (a < 0) /= (b < 0) then -0x7FFFFFFF else 0x7FFFFFFF
  | otherwise =
      let s = signum a * signum b * signum c
          r = (abs a * abs b + abs c `div` 2) `div` abs c
      in wrap32 (if s < 0 then negate r else r)

mulDivNoRound :: Int -> Int -> Int -> Int
mulDivNoRound a b c
  | c == 0 = if (a < 0) /= (b < 0) then -0x7FFFFFFF else 0x7FFFFFFF
  | otherwise =
      let s = signum a * signum b * signum c
          r = (abs a * abs b) `div` abs c
      in wrap32 (if s < 0 then negate r else r)

-- a * b / 2^16, rounded half away from zero (FT_MulFix).
mulFix :: Int -> Int -> Int
mulFix a b = let r = (abs a * abs b + 0x8000) `shiftR` 16
             in wrap32 (if (a < 0) /= (b < 0) then negate r else r)

-- a * 2^16 / b, rounded (FT_DivFix).
divFix :: Int -> Int -> Int
divFix a b
  | b == 0 = 0x7FFFFFFF
  | otherwise = let r = (abs a * 0x10000 + abs b `div` 2) `div` abs b
                in if (a < 0) /= (b < 0) then negate r else r

-- a * b / 2^14, rounded half away from zero.
mulFix14 :: Int -> Int -> Int
mulFix14 a b = let p = a * b
                   r = (abs p + 0x2000) `shiftR` 14
               in if p < 0 then negate r else r

-- (ax, ay) · (vx, vy) in 2.14, rounded.
dot14 :: Int -> Int -> Int -> Int -> Int
dot14 ax ay vx vy = let s = ax * vx + ay * vy
                        r = (abs s + 0x2000) `shiftR` 14
                    in if s < 0 then negate r else r

pixRound, pixFloor, pixCeil :: Int -> Int
pixRound v = (v + 32) .&. complement 63
pixFloor v = v .&. complement 63
pixCeil v = (v + 63) .&. complement 63

-- Normalise a vector to length 0x4000 (2.14), FreeType's way (ttinterp's
-- Normalize over FT_Vector_NormLen, with its 32-bit wrap-arounds), so a
-- diagonal vector has the same last bit. 'Nothing' for the zero vector,
-- which leaves the vector being set unchanged.
normalise :: Int -> Int -> Maybe (Int, Int)
normalise x0 y0
  | x0 == 0 && y0 == 0 = Nothing
  | otherwise = let (vx, vy) = normLen (wrap32 x0) (wrap32 y0)
                in Just (vx `quot` 4, vy `quot` 4)

-- FT_Vector_NormLen: the vector scaled to length 0x10000 (16.16).
normLen :: Int -> Int -> (Int, Int)
normLen x_ y_
  | x == 0 = (0, if y > 0 then sy * 0x10000 else y_)
  | y == 0 = (if x > 0 then sx * 0x10000 else x_, 0)
  | otherwise =
      let l0 = est x y
          shift0 = 31 - msb l0
          shift = shift0 - (15 + (if l0 >= (0xAAAAAAAA :: Word32) `shiftR` shift0 then 1 else 0))
          (x', y', l) | shift > 0 = let a = x `shiftL` shift; b = y `shiftL` shift in (a, b, est a b)
                      | otherwise = (x `shiftR` negate shift, y `shiftR` negate shift, l0 `shiftR` negate shift)
          xi = fromIntegral x' :: Int32; yi = fromIntegral y' :: Int32
          newton :: Int32 -> (Word32, Word32)
          newton b =
            let u = fromIntegral (xi + ((xi * b) `shiftR` 16)) :: Word32
                v = fromIntegral (yi + ((yi * b) `shiftR` 16)) :: Word32
                z1 = negate (fromIntegral (u * u + v * v) :: Int32) `quot` 0x200
                z = (z1 * ((0x10000 + b) `shiftR` 8)) `quot` 0x10000
            in if z > 0 then newton (b + z) else (u, v)
          (uu, vv) = newton (0x10000 - fromIntegral l)
      in (sx * fromIntegral uu, sy * fromIntegral vv)
  where
    sx = if x_ < 0 then -1 else 1
    sy = if y_ < 0 then -1 else 1
    x = fromIntegral (abs x_) :: Word32
    y = fromIntegral (abs y_) :: Word32
    est a b = if a > b then a + (b `shiftR` 1) else b + (a `shiftR` 1)
    msb w = finiteBitSize w - 1 - countLeadingZeros w

------------------------------------------------------------------------------
-- Rounding

roundBy :: Ex s -> Int -> ST s Int
roundBy ex d = do
  st <- rd ex rRound
  if st == rdSuper || st == rdSuper45 then do
    per <- rd ex rPeriod; ph <- rd ex rPhase; th <- rd ex rThresh
    let per' = max 1 per
        fl v = if st == rdSuper then v .&. negate per' else (v `div` per') * per'
    return $ if d >= 0
      then let v = fl (d - ph + th) + ph in if v < 0 then ph else v
      else let v = negate (fl (th - ph - d)) - ph in if v > 0 then negate ph else v
  else return (roundSimple st d)

roundSimple :: Int -> Int -> Int
roundSimple st d
  | d >= 0 = let v = pos d in if v < 0 then floorVal else v
  | otherwise = let v = negate (pos (negate d)) in if v > 0 then negate floorVal else v
  where
    pos x | st == rdHalf = pixFloor x + 32
          | st == rdGrid = pixRound x
          | st == rdDouble = (x + 16) .&. complement 31
          | st == rdDown = pixFloor x
          | st == rdUp = pixCeil x
          | otherwise = x
    floorVal = if st == rdHalf then 32 else 0

setSuper :: Ex s -> Int -> Int -> ST s ()
setSuper ex grid sel = do
  let period0 = case sel .&. 0xC0 of
        0x00 -> grid `div` 2
        0x40 -> grid
        0x80 -> grid * 2
        _ -> grid
      phase0 = case sel .&. 0x30 of
        0x00 -> 0
        0x10 -> period0 `shiftR` 2
        0x20 -> period0 `shiftR` 1
        _ -> period0 * 3 `div` 4
      thresh0 = if sel .&. 0x0F == 0 then period0 - 1
                else ((sel .&. 0x0F) - 4) * period0 `div` 8
  wr ex rPeriod (period0 `shiftR` 8)
  wr ex rPhase (phase0 `shiftR` 8)
  wr ex rThresh (thresh0 `shiftR` 8)

------------------------------------------------------------------------------
-- Projection and movement

getCur, getOrg :: Zone s -> Int -> ST s (Int, Int)
getCur z p = (,) <$> readArray (zCurX z) p <*> readArray (zCurY z) p
getOrg z p = (,) <$> readArray (zOrgX z) p <*> readArray (zOrgY z) p

project :: Ex s -> Int -> Int -> ST s Int
project ex dx dy = do
  vx <- rd ex rPvX; vy <- rd ex rPvY
  return (dot14 dx dy vx vy)

dualProject :: Ex s -> Int -> Int -> ST s Int
dualProject ex dx dy = do
  vx <- rd ex rDvX; vy <- rd ex rDvY
  return (dot14 dx dy vx vy)

computeFdotP :: Ex s -> ST s ()
computeFdotP ex = do
  px <- rd ex rPvX; py <- rd ex rPvY; fx <- rd ex rFvX; fy <- rd ex rFvY
  let d = (px * fx + py * fy) `shiftR` 14
  wr ex rFdotP (if abs d < 0x400 then 0x4000 else d)

-- Move point p of z by distance d along the freedom vector (projected
-- distance), touching it. x moves are ignored (v40 backward compatibility);
-- y moves stop once IUP has run in both directions.
movePoint :: Ex s -> Zone s -> Int -> Int -> ST s ()
movePoint ex z p d = do
  fx <- rd ex rFvX; fy <- rd ex rFvY; fdp <- rd ex rFdotP
  when (fx /= 0) $ touch z p 1
  when (fy /= 0) $ do
    done <- iupDone ex
    unless done $ do
      y <- readArray (zCurY z) p
      writeArray (zCurY z) p (wrap32 (y + mulDiv d fy fdp))
    touch z p 2

-- Move without touching (SHC, SHZ): x ignored, y as 'movePoint'.
shiftY :: Ex s -> Zone s -> Int -> Int -> Bool -> ST s ()
shiftY ex z p dy t = do
  done <- iupDone ex
  unless done $ do
    y <- readArray (zCurY z) p
    writeArray (zCurY z) p (wrap32 (y + dy))
  when t $ touch z p 2

-- Move an original point (MSIRP/MIRP in the twilight zone).
moveOrig :: Ex s -> Zone s -> Int -> Int -> ST s ()
moveOrig ex z p d = do
  fx <- rd ex rFvX; fy <- rd ex rFvY; fdp <- rd ex rFdotP
  when (fx /= 0) $ do
    x <- readArray (zOrgX z) p
    writeArray (zOrgX z) p (wrap32 (x + mulDiv d fx fdp))
  when (fy /= 0) $ do
    y <- readArray (zOrgY z) p
    writeArray (zOrgY z) p (wrap32 (y + mulDiv d fy fdp))

iupDone :: Ex s -> ST s Bool
iupDone ex = do
  a <- rd ex rIupX; b <- rd ex rIupY
  return (a /= 0 && b /= 0)

touch :: Zone s -> Int -> Int -> ST s ()
touch z p bit = readArray (zTouch z) p >>= writeArray (zTouch z) p . (.|. bit)

-- Projected distance of a cur point from another (zones may differ).
projCur :: Ex s -> Zone s -> Int -> Zone s -> Int -> ST s Int
projCur ex za a zb b = do
  (ax, ay) <- getCur za a; (bx, by) <- getCur zb b
  project ex (ax - bx) (ay - by)

-- Dual-projected original distance; through the unscaled originals for two
-- glyph-zone points (FreeType's 'orus' path), else the scaled originals.
projOrigDist :: Ex s -> Zone s -> Int -> Zone s -> Int -> ST s Int
projOrigDist ex za a zb b = do
  z0 <- rd ex rZp0; z1 <- rd ex rZp1
  if z0 == 0 || z1 == 0 then do
    (ax, ay) <- getOrg za a; (bx, by) <- getOrg zb b
    dualProject ex (ax - bx) (ay - by)
  else do
    ax <- readArray (zOrusX za) a; ay <- readArray (zOrusY za) a
    bx <- readArray (zOrusX zb) b; by <- readArray (zOrusY zb) b
    kx <- readSTRef (exOrusX ex); ky <- readSTRef (exOrusY ex)
    let dx = round (ax - bx); dy = round (ay - by)
    if kx == 0 then dualProject ex dx dy                       -- composite: 26.6 already
    else if kx == ky then (`mulFix` kx) <$> dualProject ex dx dy
    else dualProject ex (mulFix dx kx) (mulFix dy ky)

------------------------------------------------------------------------------
-- The interpreter loop

data Frame = Frame !BS.ByteString !Int !BS.ByteString !Int
  -- return code, return pc, the body being looped, calls left

-- | Run a program. 'False' on a fatal error (see the module header).
run :: forall s. Ex s -> BS.ByteString -> ST s Bool
run ex code0 = go code0 0 [] 0
  where
    go :: BS.ByteString -> Int -> [Frame] -> Int -> ST s Bool
    go code pc frames depth
      | pc >= BS.length code = case frames of
          [] -> return True
          Frame rc rpc body n : fs
            | n > 1 -> go body 0 (Frame rc rpc body (n - 1) : fs) depth
            | otherwise -> go rc rpc fs (depth - 1)
      | otherwise = do
          fuel <- rd ex rFuel
          if fuel <= 0 then return False else do
            wr ex rFuel (fuel - 1)
            let op = fromIntegral (BU.unsafeIndex code pc) :: Int
            r <- step ex code pc op
            case r of
              Next pc' -> go code pc' frames depth
              Fail -> return False
              Call body n pc'
                | depth >= maxCallDepth -> return False
                | n <= 0 -> go code pc' frames depth
                | otherwise -> go body 0 (Frame code pc' body n : frames) (depth + 1)
              Return -> case frames of
                [] -> return False
                Frame rc rpc body n : fs
                  | n > 1 -> go body 0 (Frame rc rpc body (n - 1) : fs) depth
                  | otherwise -> go rc rpc fs (depth - 1)

data Res = Next !Int | Fail | Call !BS.ByteString !Int !Int | Return

-- Length of the instruction at pc (with its inline data).
insLen :: BS.ByteString -> Int -> Int
insLen code pc = case fromIntegral (BU.unsafeIndex code pc) :: Int of
  0x40 -> 2 + at (pc + 1)
  0x41 -> 2 + 2 * at (pc + 1)
  op | op >= 0xB0 && op <= 0xB7 -> 1 + (op - 0xAF)
     | op >= 0xB8 && op <= 0xBF -> 1 + 2 * (op - 0xB7)
     | otherwise -> 1
  where at i = if i < BS.length code then fromIntegral (BU.unsafeIndex code i) else 0

-- From just after an IF (or ELSE), the pc after the matching ELSE (when
-- wanted) or EIF.
skipBranch :: BS.ByteString -> Int -> Bool -> Maybe Int
skipBranch code = scan (0 :: Int)
  where
    scan lvl pc stopAtElse
      | pc >= BS.length code = Nothing
      | otherwise =
          let op = BU.unsafeIndex code pc
              nxt = pc + insLen code pc
          in case op of
               0x58 -> scan (lvl + 1) nxt stopAtElse
               0x59 | lvl == 0 -> Just nxt
                    | otherwise -> scan (lvl - 1) nxt stopAtElse
               0x1B | lvl == 0 && stopAtElse -> Just nxt
               _ -> scan lvl nxt stopAtElse

-- From just after FDEF/IDEF, (body, pc after the ENDF).
defBody :: BS.ByteString -> Int -> Maybe (BS.ByteString, Int)
defBody code start = scan start
  where
    scan pc
      | pc >= BS.length code = Nothing
      | otherwise = case BU.unsafeIndex code pc of
          0x2D -> Just (BS.take (pc - start) (BS.drop start code), pc + 1)
          0x2C -> Nothing
          0x89 -> Nothing
          _ -> scan (pc + insLen code pc)

-- Pop the loop count's worth of points (SLOOP), resetting the loop to 1.
loopPoints :: Ex s -> (Int -> ST s ()) -> ST s ()
loopPoints ex f = do
  n <- rd ex rLoop
  wr ex rLoop 1
  forM_ [1 .. max 1 n] $ \_ -> pop ex >>= f

step :: Ex s -> BS.ByteString -> Int -> Int -> ST s Res
step ex code pc op
  -- pushes
  | op == 0x40 = pushBytes 1 (at (pc + 1)) (pc + 2)
  | op == 0x41 = pushWords (at (pc + 1)) (pc + 2)
  | op >= 0xB0 && op <= 0xB7 = pushBytes 0 (op - 0xAF) (pc + 1)
  | op >= 0xB8 && op <= 0xBF = pushWords (op - 0xB7) (pc + 1)
  | op >= 0xE0 = mirp >> next
  | op >= 0xC0 = mdrp >> next
  | otherwise = case op of
      -- vectors
      0x00 -> setAxis True True False >> next
      0x01 -> setAxis True True True >> next
      0x02 -> setAxis True False False >> next
      0x03 -> setAxis True False True >> next
      0x04 -> setAxis False True False >> next
      0x05 -> setAxis False True True >> next
      0x06 -> vecToLine True False False >> next
      0x07 -> vecToLine True False True >> next
      0x08 -> vecToLine False False False >> next
      0x09 -> vecToLine False False True >> next
      0x86 -> vecToLine True True False >> next
      0x87 -> vecToLine True True True >> next
      0x0A -> do y <- pop ex; x <- pop ex
                 forM_ (normalise (low16 x) (low16 y)) $ \(a, b) ->
                   wr ex rPvX a >> wr ex rPvY b >> wr ex rDvX a >> wr ex rDvY b
                 computeFdotP ex >> next
      0x0B -> do y <- pop ex; x <- pop ex
                 forM_ (normalise (low16 x) (low16 y)) $ \(a, b) ->
                   wr ex rFvX a >> wr ex rFvY b
                 computeFdotP ex >> next
      0x0C -> pushOk [rPvX, rPvY]
      0x0D -> pushOk [rFvX, rFvY]
      0x0E -> do rd ex rPvX >>= wr ex rFvX; rd ex rPvY >>= wr ex rFvY
                 computeFdotP ex >> next
      0x0F -> isect >> next
      -- reference points and zones
      0x10 -> pop ex >>= wr ex rRp0 >> next
      0x11 -> pop ex >>= wr ex rRp1 >> next
      0x12 -> pop ex >>= wr ex rRp2 >> next
      0x13 -> setZone [rZp0]
      0x14 -> setZone [rZp1]
      0x15 -> setZone [rZp2]
      0x16 -> setZone [rZp0, rZp1, rZp2]
      0x17 -> do n <- pop ex
                 if n < 0 then return Fail else wr ex rLoop (min n 0xFFFF) >> next
      -- rounding state
      0x18 -> wr ex rRound rdGrid >> next
      0x19 -> wr ex rRound rdHalf >> next
      0x3D -> wr ex rRound rdDouble >> next
      0x7D -> wr ex rRound rdDown >> next
      0x7C -> wr ex rRound rdUp >> next
      0x7A -> wr ex rRound rdOff >> next
      0x76 -> do s <- pop ex; setSuper ex 0x4000 s; wr ex rRound rdSuper; next
      0x77 -> do s <- pop ex; setSuper ex 0x2D41 s; wr ex rRound rdSuper45; next
      0x1A -> pop ex >>= wr ex rMinDist >> next
      0x1D -> pop ex >>= wr ex rCutIn >> next
      0x1E -> pop ex >>= wr ex rSwCutIn >> next
      0x1F -> do v <- pop ex; wr ex rSwValue (mulFix v (exScale ex)); next
      0x4D -> wr ex rAutoFlip 1 >> next
      0x4E -> wr ex rAutoFlip 0 >> next
      0x5E -> pop ex >>= wr ex rDeltaBase >> next
      0x5F -> do v <- pop ex
                 if v < 0 || v > 6 then return Fail else wr ex rDeltaShift v >> next
      0x85 -> pop ex >> next          -- SCANCTRL
      0x8D -> pop ex >> next          -- SCANTYPE
      0x7E -> pop ex >> next          -- SANGW
      0x7F -> pop ex >> next          -- AA
      0x4F -> pop ex >> next          -- DEBUG
      0x8E -> instctrl >> next
      -- flow
      0x1B -> maybe (return Fail) (return . Next) (skipBranch code (pc + 1) False)
      0x59 -> next
      0x58 -> do c <- pop ex
                 if c /= 0 then next
                 else maybe (return Fail) (return . Next) (skipBranch code (pc + 1) True)
      0x1C -> do o <- pop ex; jump o
      0x78 -> do e <- pop ex; o <- pop ex; if e /= 0 then jump o else next
      0x79 -> do e <- pop ex; o <- pop ex; if e == 0 then jump o else next
      0x2C -> do
        f <- pop ex
        rg <- rd ex rRange
        if rg == rangeGlyph || f < 0 || f >= maxFunctions then return Fail else
          case defBody code (pc + 1) of
            Nothing -> return Fail
            Just (body, pc') -> do modifySTRef' (exFuncs ex) (IM.insert f body); return (Next pc')
      0x89 -> do
        f <- pop ex
        rg <- rd ex rRange
        if rg == rangeGlyph || f < 0 || f > 255 then return Fail else
          case defBody code (pc + 1) of
            Nothing -> return Fail
            Just (body, pc') -> do modifySTRef' (exIdefs ex) (IM.insert f body); return (Next pc')
      0x2D -> return Return
      0x2B -> do f <- pop ex; callF f 1
      0x2A -> do f <- pop ex; n <- pop ex; callF f n
      -- stack
      0x20 -> do v <- pop ex; ok1 <- push ex v; ok2 <- push ex v; pushed (ok1 && ok2)
      0x21 -> pop ex >> next
      0x22 -> wr ex rSp 0 >> next
      0x23 -> do a <- pop ex; b <- pop ex; ok1 <- push ex a; ok2 <- push ex b; pushed (ok1 && ok2)
      0x24 -> do sp <- rd ex rSp; push ex sp >>= pushed
      0x25 -> do k <- pop ex; sp <- rd ex rSp
                 v <- if k >= 1 && k <= sp then readArray (exStack ex) (sp - k) else return 0
                 push ex v >>= pushed
      0x26 -> do k <- pop ex; sp <- rd ex rSp
                 if k >= 1 && k <= sp then do
                   v <- readArray (exStack ex) (sp - k)
                   forM_ [sp - k .. sp - 2] $ \i -> readArray (exStack ex) (i + 1) >>= writeArray (exStack ex) i
                   writeArray (exStack ex) (sp - 1) v
                   next
                 else next
      0x8A -> do a <- pop ex; b <- pop ex; c <- pop ex
                 ok <- and <$> mapM (push ex) [b, a, c]
                 pushed ok
      -- storage and cvt
      0x42 -> do v <- pop ex; i <- pop ex
                 when (i >= 0 && i < exNStore ex) $ writeArray (exStore ex) i v
                 next
      0x43 -> do i <- pop ex
                 v <- if i >= 0 && i < exNStore ex then readArray (exStore ex) i else return 0
                 push ex v >>= pushed
      0x44 -> do v <- pop ex; i <- pop ex
                 when (i >= 0 && i < exNCvt ex) $ writeArray (exCvt ex) i v
                 next
      0x70 -> do v <- pop ex; i <- pop ex
                 when (i >= 0 && i < exNCvt ex) $ writeArray (exCvt ex) i (mulFix v (exScale ex))
                 next
      0x45 -> do i <- pop ex
                 v <- if i >= 0 && i < exNCvt ex then readArray (exCvt ex) i else return 0
                 push ex v >>= pushed
      -- measuring
      0x46 -> gc False
      0x47 -> gc True
      0x48 -> scfs >> next
      0x49 -> md True
      0x4A -> md False
      0x4B -> do pv <- rd ex rPvY; push ex (if pv /= 0 then exPpemY ex else exPpemX ex) >>= pushed
      0x4C -> push ex (64 * exPpemY ex) >>= pushed
      0x88 -> do s <- pop ex; push ex (getinfo s) >>= pushed
      -- arithmetic and logic
      0x50 -> cmp (<)
      0x51 -> cmp (<=)
      0x52 -> cmp (>)
      0x53 -> cmp (>=)
      0x54 -> cmp (==)
      0x55 -> cmp (/=)
      0x56 -> do v <- pop ex; r <- roundBy ex v; push ex (fromEnum (r .&. 127 == 64)) >>= pushed
      0x57 -> do v <- pop ex; r <- roundBy ex v; push ex (fromEnum (r .&. 127 == 0)) >>= pushed
      0x5A -> do b <- pop ex; a <- pop ex; push ex (fromEnum (a /= 0 && b /= 0)) >>= pushed
      0x5B -> do b <- pop ex; a <- pop ex; push ex (fromEnum (a /= 0 || b /= 0)) >>= pushed
      0x5C -> do a <- pop ex; push ex (fromEnum (a == 0)) >>= pushed
      0x60 -> arith (+)
      0x61 -> arith (-)
      0x62 -> do b <- pop ex; a <- pop ex
                 if b == 0 then return Fail else push ex (mulDivNoRound a 64 b) >>= pushed
      0x63 -> do b <- pop ex; a <- pop ex; push ex (mulDiv a b 64) >>= pushed
      0x64 -> do a <- pop ex; push ex (abs a) >>= pushed
      0x65 -> do a <- pop ex; push ex (negate a) >>= pushed
      0x66 -> do a <- pop ex; push ex (pixFloor a) >>= pushed
      0x67 -> do a <- pop ex; push ex (pixCeil a) >>= pushed
      0x8B -> do b <- pop ex; a <- pop ex; push ex (max a b) >>= pushed
      0x8C -> do b <- pop ex; a <- pop ex; push ex (min a b) >>= pushed
      _ | op >= 0x68 && op <= 0x6B -> do a <- pop ex; r <- roundBy ex a; push ex r >>= pushed
        | op >= 0x6C && op <= 0x6F -> next          -- NROUND: no engine compensation
      -- points
      0x2E -> mdap False >> next
      0x2F -> mdap True >> next
      0x30 -> iup False >> next
      0x31 -> iup True >> next
      0x32 -> shp False >> next
      0x33 -> shp True >> next
      0x34 -> shc False >> next
      0x35 -> shc True >> next
      0x36 -> shz False >> next
      0x37 -> shz True >> next
      0x38 -> shpix >> next
      0x39 -> ip >> next
      0x3A -> msirp False >> next
      0x3B -> msirp True >> next
      0x3C -> alignrp >> next
      0x3E -> miap False >> next
      0x3F -> miap True >> next
      0x27 -> alignpts >> next
      0x29 -> utp >> next
      0x80 -> flippt >> next
      0x81 -> fliprg True >> next
      0x82 -> fliprg False >> next
      0x5D -> deltap 0 >> next
      0x71 -> deltap 16 >> next
      0x72 -> deltap 32 >> next
      0x73 -> deltac 0 >> next
      0x74 -> deltac 16 >> next
      0x75 -> deltac 32 >> next
      _ -> do
        ids <- readSTRef (exIdefs ex)
        case IM.lookup op ids of
          Just body -> return (Call body 1 (pc + 1))
          Nothing -> return Fail
  where
    next = return (Next (pc + 1))
    at i = if i < BS.length code then fromIntegral (BU.unsafeIndex code i) else 0 :: Int
    pushed ok = if ok then next else return Fail
    pushOk rs = mapM (rd ex) rs >>= fmap and . mapM (push ex) >>= pushed

    pushBytes skip n start
      | start + n > BS.length code = return Fail
      | otherwise = do
          ok <- foldM (\o i -> if o then push ex (at (start + i)) else return False) True [0 .. n - 1]
          if ok then return (Next (start + n)) else return Fail
      where _ = skip :: Int
    pushWords n start
      | start + 2 * n > BS.length code = return Fail
      | otherwise = do
          let w i = let v = at (start + 2 * i) * 256 + at (start + 2 * i + 1)
                    in if v >= 0x8000 then v - 0x10000 else v
          ok <- foldM (\o i -> if o then push ex (w i) else return False) True [0 .. n - 1]
          if ok then return (Next (start + 2 * n)) else return Fail

    jump o
      | o == 0 = return Fail          -- a jump to itself never ends
      | pc + o < 0 || pc + o > BS.length code = return Fail
      | otherwise = return (Next (pc + o))

    callF f n = do
      fs <- readSTRef (exFuncs ex)
      case IM.lookup f fs of
        Nothing -> return Fail
        Just body -> return (Call body n (pc + 1))

    cmp f = do b <- pop ex; a <- pop ex; push ex (fromEnum (f a b)) >>= pushed
    arith f = do b <- pop ex; a <- pop ex; push ex (f a b) >>= pushed

    setZone rs = do
      z <- pop ex
      when (z == 0 || z == 1) $ forM_ rs $ \r -> wr ex r z
      next

    setAxis pv fv isX = do
      let (a, b) = if isX then (0x4000, 0) else (0, 0x4000)
      when pv $ wr ex rPvX a >> wr ex rPvY b >> wr ex rDvX a >> wr ex rDvY b
      when fv $ wr ex rFvX a >> wr ex rFvY b
      computeFdotP ex

    -- SPVTL / SFVTL / SDPVTL: the line from point p2 (zp2) to p1 (zp1).
    vecToLine pv dual perp = do
      i1 <- pop ex; i2 <- pop ex
      z1 <- zp ex rZp1; z2 <- zp ex rZp2
      when (inZone z1 i2 && inZone z2 i1) $ do
        (ax, ay) <- getCur z1 i2; (bx, by) <- getCur z2 i1
        -- FreeType's Ins_SxVTL / SDPVTL: a zero vector is the x axis, and
        -- unrotated (for SDPVTL, from then on)
        let towards p0 (a0, b0)
              | a0 == 0 && b0 == 0 = ((0x4000, 0), False)
              | p0 = ((negate b0, a0), True)
              | otherwise = ((a0, b0), False)
            unit (a, b) = maybe (0x4000, 0) id (normalise a b)
        if pv && dual then do
          (ox, oy) <- getOrg z1 i2; (px, py) <- getOrg z2 i1
          let zeroOrg = ox == px && oy == py
              (dv, _) = towards perp (ox - px, oy - py)
              (pvv, _) = towards (perp && not zeroOrg) (ax - bx, ay - by)
              (mx, my) = unit dv; (nx, ny) = unit pvv
          wr ex rDvX mx; wr ex rDvY my; wr ex rPvX nx; wr ex rPvY ny
        else do
          let (nx, ny) = unit (fst (towards perp (ax - bx, ay - by)))
          if pv then wr ex rPvX nx >> wr ex rPvY ny >> wr ex rDvX nx >> wr ex rDvY ny
                else wr ex rFvX nx >> wr ex rFvY ny
        computeFdotP ex

    isect = do
      b1 <- pop ex; b0 <- pop ex; a1 <- pop ex; a0 <- pop ex; p <- pop ex
      zA <- zp ex rZp1; zB <- zp ex rZp0; zP <- zp ex rZp2
      when (inZone zA a0 && inZone zA a1 && inZone zB b0 && inZone zB b1 && inZone zP p) $ do
        (pa0x, pa0y) <- getCur zA a0; (pa1x, pa1y) <- getCur zA a1
        (pb0x, pb0y) <- getCur zB b0; (pb1x, pb1y) <- getCur zB b1
        let dax = pa1x - pa0x; day = pa1y - pa0y
            dbx = pb1x - pb0x; dby = pb1y - pb0y
            dx = pb0x - pa0x; dy = pb0y - pa0y
            discr = fromIntegral dax * fromIntegral (negate dby) + fromIntegral day * fromIntegral dbx :: Double
            dotp = fromIntegral dax * fromIntegral dbx + fromIntegral day * fromIntegral dby :: Double
            val = fromIntegral dx * fromIntegral (negate dby) + fromIntegral dy * fromIntegral dbx :: Double
        if 19 * abs discr > abs dotp && discr /= 0 then do
          let t = val / discr
          -- y only: x stays (v40 ignores x moves)
          writeArray (zCurY zP) p (round (fromIntegral pa0y + t * fromIntegral day))
        else
          writeArray (zCurY zP) p ((pa0y + pa1y + pb0y + pb1y) `div` 4)
        touch zP p 3

    instctrl = do
      sel <- pop ex; v <- pop ex
      rg <- rd ex rRange
      when (rg == rangePrep && sel >= 1 && sel <= 3) $ do
        let k = 1 `shiftL` (sel - 1)
        c <- rd ex rInstCtl
        wr ex rInstCtl ((c .&. complement k) .|. (if v /= 0 then k else 0))

    -- FreeType v40 rendering grey (FT_LOAD_TARGET_NORMAL): version 40,
    -- subpixel hinting, subpixel positioned, symmetrical smoothing and
    -- "ClearType hinting with grayscale rendering"; not rotated, not
    -- stretched, not the old bi-level grayscale, not vertical LCD.
    getinfo s =
      (if testBit s 0 then 40 else 0)
      .|. (if testBit s 6 then 1 `shiftL` 13 else 0)
      .|. (if testBit s 10 then 1 `shiftL` 17 else 0)
      .|. (if testBit s 11 then 1 `shiftL` 18 else 0)
      .|. (if testBit s 12 then 1 `shiftL` 19 else 0)

    gc orig = do
      p <- pop ex
      z <- zp ex rZp2
      v <- if not (inZone z p) then return 0
           else if orig then do (x, y) <- getOrg z p; dualProject ex x y
           else do (x, y) <- getCur z p; project ex x y
      push ex v >>= pushed

    scfs = do
      v <- pop ex; p <- pop ex
      z <- zp ex rZp2
      when (inZone z p) $ do
        (x, y) <- getCur z p
        k <- project ex x y
        movePoint ex z p (v - k)
        g2 <- rd ex rZp2
        when (g2 == 0) $ do
          readArray (zCurX z) p >>= writeArray (zOrgX z) p
          readArray (zCurY z) p >>= writeArray (zOrgY z) p

    md cur = do
      k <- pop ex; l <- pop ex
      z0 <- zp ex rZp0; z1 <- zp ex rZp1
      v <- if not (inZone z0 l && inZone z1 k) then return 0
           else if cur then projCur ex z0 l z1 k
           else projOrigDist ex z0 l z1 k
      push ex v >>= pushed

    mdap rnd = do
      p <- pop ex
      z <- zp ex rZp0
      when (inZone z p) $ do
        d <- if rnd then do
               (x, y) <- getCur z p
               c <- project ex x y
               r <- roundBy ex c
               return (r - c)
             else return 0
        movePoint ex z p d
      wr ex rRp0 p; wr ex rRp1 p

    miap rnd = do
      cvtI <- pop ex; p <- pop ex
      z <- zp ex rZp0
      when (inZone z p && cvtI >= 0 && cvtI < exNCvt ex) $ do
        dist0 <- readArray (exCvt ex) cvtI
        g0 <- rd ex rZp0
        when (g0 == 0) $ do
          fx <- rd ex rFvX; fy <- rd ex rFvY
          writeArray (zOrgX z) p (mulFix14 dist0 fx); writeArray (zOrgY z) p (mulFix14 dist0 fy)
          writeArray (zCurX z) p (mulFix14 dist0 fx); writeArray (zCurY z) p (mulFix14 dist0 fy)
        (x, y) <- getCur z p
        orgD <- project ex x y
        dist <- if rnd then do
                  cut <- rd ex rCutIn
                  roundBy ex (if abs (dist0 - orgD) > cut then orgD else dist0)
                else return dist0
        movePoint ex z p (dist - orgD)
      wr ex rRp0 p; wr ex rRp1 p

    msirp setRp0 = do
      d <- pop ex; p <- pop ex
      z0 <- zp ex rZp0; z1 <- zp ex rZp1
      r0 <- rd ex rRp0
      when (inZone z1 p && inZone z0 r0) $ do
        g1 <- rd ex rZp1
        when (g1 == 0) $ do
          getOrg z0 r0 >>= \(x, y) -> writeArray (zOrgX z1) p x >> writeArray (zOrgY z1) p y
          moveOrig ex z1 p d
          getOrg z1 p >>= \(x, y) -> writeArray (zCurX z1) p x >> writeArray (zCurY z1) p y
        dist <- projCur ex z1 p z0 r0
        movePoint ex z1 p (d - dist)
        wr ex rRp1 r0; wr ex rRp2 p
        when setRp0 $ wr ex rRp0 p

    -- MDRP[abcde]: a = set rp0, b = minimum distance, c = round, de = type.
    mdrp = do
      p <- pop ex
      z0 <- zp ex rZp0; z1 <- zp ex rZp1
      r0 <- rd ex rRp0
      when (inZone z1 p && inZone z0 r0) $ do
        orgD0 <- projOrigDist ex z1 p z0 r0
        swc <- rd ex rSwCutIn; swv <- rd ex rSwValue
        let orgD = if swc > 0 && orgD0 < swv + swc && orgD0 > swv - swc
                     then (if orgD0 >= 0 then swv else negate swv) else orgD0
        dist0 <- if testBit op 2 then roundBy ex orgD else return orgD
        dist <- minDist orgD dist0
        cur <- projCur ex z1 p z0 r0
        movePoint ex z1 p (dist - cur)
      wr ex rRp1 r0; wr ex rRp2 p
      when (testBit op 4) $ wr ex rRp0 p

    mirp = do
      cvtI1 <- (+ 1) <$> pop ex
      p <- pop ex
      z0 <- zp ex rZp0; z1 <- zp ex rZp1
      r0 <- rd ex rRp0
      when (inZone z1 p && inZone z0 r0 && cvtI1 >= 0 && cvtI1 <= exNCvt ex) $ do
        cvt0 <- if cvtI1 == 0 then return 0 else readArray (exCvt ex) (cvtI1 - 1)
        swc <- rd ex rSwCutIn; swv <- rd ex rSwValue
        let cvt1 = if abs (cvt0 - swv) < swc then (if cvt0 >= 0 then swv else negate swv) else cvt0
        g0 <- rd ex rZp0; g1 <- rd ex rZp1
        when (g1 == 0) $ do
          fx <- rd ex rFvX; fy <- rd ex rFvY
          (ox, oy) <- getOrg z0 r0
          let nx = ox + mulFix14 cvt1 fx; ny = oy + mulFix14 cvt1 fy
          writeArray (zOrgX z1) p nx; writeArray (zOrgY z1) p ny
          writeArray (zCurX z1) p nx; writeArray (zCurY z1) p ny
        (ax, ay) <- getOrg z1 p; (bx, by) <- getOrg z0 r0
        orgD <- dualProject ex (ax - bx) (ay - by)
        cur <- projCur ex z1 p z0 r0
        flipOn <- rd ex rAutoFlip
        let cvt2 = if flipOn /= 0 && (orgD `xor` cvt1) < 0 then negate cvt1 else cvt1
        cut <- rd ex rCutIn
        dist0 <- if testBit op 2
                   then roundBy ex (if g0 == g1 && abs (cvt2 - orgD) > cut then orgD else cvt2)
                   else return cvt2
        dist <- minDist orgD dist0
        movePoint ex z1 p (dist - cur)
      wr ex rRp1 r0; wr ex rRp2 p
      when (testBit op 4) $ wr ex rRp0 p

    minDist orgD d
      | testBit op 3 = do
          m <- rd ex rMinDist
          return $ if orgD >= 0 then max d m else min d (negate m)
      | otherwise = return d

    alignrp = do
      z0 <- zp ex rZp0; z1 <- zp ex rZp1
      r0 <- rd ex rRp0
      loopPoints ex $ \p ->
        when (inZone z1 p && inZone z0 r0) $ do
          d <- projCur ex z1 p z0 r0
          movePoint ex z1 p (negate d)

    alignpts = do
      p2 <- pop ex; p1 <- pop ex
      z0 <- zp ex rZp0; z1 <- zp ex rZp1
      when (inZone z1 p1 && inZone z0 p2) $ do
        d <- (`div` 2) <$> projCur ex z0 p2 z1 p1
        movePoint ex z1 p1 d
        movePoint ex z0 p2 (negate d)

    utp = do
      p <- pop ex
      z <- zp ex rZp0
      when (inZone z p) $ do
        fx <- rd ex rFvX; fy <- rd ex rFvY
        let clear = (if fx /= 0 then 1 else 0) .|. (if fy /= 0 then 2 else 0)
        readArray (zTouch z) p >>= writeArray (zTouch z) p . (.&. complement clear)

    flippt = do
      z <- zp ex rZp0
      done <- iupDone ex
      loopPoints ex $ \p -> when (inZone z p && not done) $
        readArray (zOn z) p >>= writeArray (zOn z) p . not

    fliprg on = do
      hi <- pop ex; lo <- pop ex
      z <- zp ex rZp0
      done <- iupDone ex
      when (not done && lo >= 0 && hi < zN z && lo <= hi) $
        forM_ [lo .. hi] $ \p -> writeArray (zOn z) p on

    -- The displacement of the reference point (rp2 in zp1, or rp1 in zp0
    -- for the [1] forms), along the freedom vector: (y part, zone, point).
    displacement useRp1 = do
      (zr, r) <- if useRp1 then (,) <$> rd ex rZp0 <*> rd ex rRp1
                 else (,) <$> rd ex rZp1 <*> rd ex rRp2
      z <- zoneOf ex zr
      if not (inZone z r) then return Nothing else do
        (cx, cy) <- getCur z r; (ox, oy) <- getOrg z r
        d <- project ex (cx - ox) (cy - oy)
        fy <- rd ex rFvY; fdp <- rd ex rFdotP
        return (Just (mulDiv d fy fdp, zr, r))

    shp useRp1 = do
      disp <- displacement useRp1
      z <- zp ex rZp2
      loopPoints ex $ \p -> case disp of
        Just (dy, _, _) | inZone z p -> do
          fx <- rd ex rFvX; fy <- rd ex rFvY
          when (fx /= 0) $ touch z p 1
          when (fy /= 0) $ shiftY ex z p dy True
        _ -> return ()

    shc useRp1 = do
      c <- pop ex
      disp <- displacement useRp1
      g2 <- rd ex rZp2
      z <- zoneOf ex g2
      let ends = zEnds z
          (lo, hi) = bounds ends
          nC = if hi >= lo then hi - lo + 1 else 0
          -- the twilight zone counts as one contour of all its points
          twi = g2 == 0
      case disp of
        Just (dy, zr, r) | c >= 0 && c < (if twi then 1 else nC) -> do
          let start = if twi || c == 0 then 0 else ends ! (c - 1) + 1
              end = if twi then zN z - 1 else ends ! c
          fx <- rd ex rFvX; fy <- rd ex rFvY
          -- SHC touches what it moves (FreeType's Move_Zp2_Point(..., TRUE));
          -- SHZ does not
          forM_ [start .. min end (zN z - 1)] $ \p ->
            when (not (zr == g2 && p == r)) $ do
              when (fx /= 0) $ touch z p 1
              when (fy /= 0) $ shiftY ex z p dy True
        _ -> return ()

    shz useRp1 = do
      e <- pop ex
      disp <- displacement useRp1
      when (e == 0 || e == 1) $ do
        z <- zoneOf ex e
        let ends = zEnds z
            (lo, hi) = bounds ends
            limit | e == 0 = zN z
                  | hi >= lo = ends ! hi + 1
                  | otherwise = 0
        case disp of
          Just (dy, zr, r) -> do
            fy <- rd ex rFvY
            forM_ [0 .. min limit (zN z) - 1] $ \p ->
              when (not (zr == e && p == r) && fy /= 0) $ shiftY ex z p dy False
          Nothing -> return ()

    shpix = do
      d <- pop ex
      z <- zp ex rZp2
      g2 <- rd ex rZp2
      fx <- rd ex rFvX; fy <- rd ex rFvY
      comp <- rd ex rComposite
      done <- iupDone ex
      let dy = mulFix14 d fy
      loopPoints ex $ \p -> when (inZone z p) $ do
        t <- readArray (zTouch z) p
        when (fx /= 0) $ touch z p 1
        when (g2 == 0 || (not done && ((comp /= 0 && fy /= 0) || testBit t 1))) $
          when (fy /= 0) $ shiftY ex z p dy True

    ip = do
      z0 <- zp ex rZp0; z1 <- zp ex rZp1; z2 <- zp ex rZp2
      r1 <- rd ex rRp1; r2 <- rd ex rRp2
      g0 <- rd ex rZp0; g1 <- rd ex rZp1; g2 <- rd ex rZp2
      let twilight = g0 == 0 || g1 == 0 || g2 == 0
          good = inZone z0 r1 && inZone z1 r2
      oldRange <- if not good then return 0
                  else if twilight then do (ax, ay) <- getOrg z1 r2; (bx, by) <- getOrg z0 r1
                                           dualProject ex (ax - bx) (ay - by)
                  else orusDist z1 r2 z0 r1
      curRange <- if good then projCur ex z1 r2 z0 r1 else return 0
      loopPoints ex $ \p -> when (inZone z2 p && good) $ do
        orgD <- if twilight then do (ax, ay) <- getOrg z2 p; (bx, by) <- getOrg z0 r1
                                    dualProject ex (ax - bx) (ay - by)
                else orusDist z2 p z0 r1
        curD <- projCur ex z2 p z0 r1
        let newD | orgD /= 0 = if oldRange /= 0 then mulDiv orgD curRange oldRange else curD
                 | otherwise = 0
        movePoint ex z2 p (newD - curD)

    orusDist za a zb b = do
      ax <- readArray (zOrusX za) a; ay <- readArray (zOrusY za) a
      bx <- readArray (zOrusX zb) b; by <- readArray (zOrusY zb) b
      kx <- readSTRef (exOrusX ex); ky <- readSTRef (exOrusY ex)
      let dx = round (ax - bx); dy = round (ay - by)
      -- IP's ranges are ratios: FreeType takes them on the unscaled orus
      -- when both axes share a scale
      if kx == 0 || kx == ky then dualProject ex dx dy
      else dualProject ex (mulFix dx kx) (mulFix dy ky)

    -- IUP: x is a no-op here (x never moves), but still counts toward the
    -- "IUP in both directions" that ends y moves.
    iup isX = do
      done <- iupDone ex
      unless done $ do
        if isX then wr ex rIupX 1 else do
          wr ex rIupY 1
          z <- readSTRef (exGlyph ex)
          iupY z

    deltap base = do
      n <- pop ex
      z <- zp ex rZp0
      db <- rd ex rDeltaBase; ds <- rd ex rDeltaShift
      comp <- rd ex rComposite
      forM_ [1 .. max 0 (min n 0xFFFF)] $ \_ -> do
        p <- pop ex; arg <- pop ex
        when (inZone z p) $ do
          let ppem = db + base + ((arg .&. 0xF0) `shiftR` 4)
          when (ppem == exPpemY ex) $ do
            let s0 = (arg .&. 0xF) - 8
                s = if s0 >= 0 then s0 + 1 else s0
                amount = s * 64 `div` (1 `shiftL` ds)
            done <- iupDone ex
            fy <- rd ex rFvY
            t <- readArray (zTouch z) p
            when (not done && ((comp /= 0 && fy /= 0) || testBit t 1)) $
              movePoint ex z p amount

    deltac base = do
      n <- pop ex
      db <- rd ex rDeltaBase; ds <- rd ex rDeltaShift
      forM_ [1 .. max 0 (min n 0xFFFF)] $ \_ -> do
        i <- pop ex; arg <- pop ex
        when (i >= 0 && i < exNCvt ex) $ do
          let ppem = db + base + ((arg .&. 0xF0) `shiftR` 4)
          when (ppem == exPpemY ex) $ do
            let s0 = (arg .&. 0xF) - 8
                s = if s0 >= 0 then s0 + 1 else s0
            v <- readArray (exCvt ex) i
            writeArray (exCvt ex) i (v + s * 64 `div` (1 `shiftL` ds))

-- Interpolate untouched points in y between their touched neighbours on the
-- same contour (IUP[y]).
iupY :: Zone s -> ST s ()
iupY z = do
  let ends = zEnds z
      (lo, hi) = bounds ends
  forM_ [lo .. hi] $ \c -> do
    let start = if c == lo then 0 else ends ! (c - 1) + 1
        end = min (ends ! c) (zN z - 1)
    when (start <= end) $ do
      touched <- filterM' (\p -> (`testBit` 1) <$> readArray (zTouch z) p) [start .. end]
      case touched of
        [] -> return ()
        [t] -> do
          -- one touched point: shift the whole contour with it
          c0 <- readArray (zCurY z) t; o0 <- readArray (zOrgY z) t
          forM_ [start .. end] $ \p -> when (p /= t) $
            readArray (zCurY z) p >>= writeArray (zCurY z) p . (+ (c0 - o0))
        (t0 : _) -> do
          let ts = touched ++ [t0]
          forM_ (zip ts (tail ts)) $ \(a, b) -> interp a b
  where
    -- FreeType's _iup_worker_interpolate: the references are ordered by
    -- their unscaled (orus) positions, points outside them shift with the
    -- nearer one, and points between are placed by the orus ratio.
    interp a b = do
      let ps = between a b
      unless (null ps) $ do
        ua <- readArray (zOrusY z) a; ub <- readArray (zOrusY z) b
        let (r1, r2) = if ua > ub then (b, a) else (a, b)
        u1 <- round <$> readArray (zOrusY z) r1; u2 <- round <$> readArray (zOrusY z) r2
        o1 <- readArray (zOrgY z) r1; o2 <- readArray (zOrgY z) r2
        c1 <- readArray (zCurY z) r1; c2 <- readArray (zCurY z) r2
        let d1 = c1 - o1; d2 = c2 - o2
            trivial = c1 == c2 || u1 == u2
            sc = if trivial then 0 else divFix (c2 - c1) (u2 - u1)
        forM_ ps $ \p -> do
          o <- readArray (zOrgY z) p
          v <- if | o <= o1 -> return (o + d1)
                  | o >= o2 -> return (o + d2)
                  | trivial -> return c1
                  | otherwise -> do u <- round <$> readArray (zOrusY z) p
                                    return (c1 + mulFix (u - u1) sc)
          writeArray (zCurY z) p (wrap32 v)
    -- Points strictly after a and before b, wrapping round the contour.
    between a b = [ p | p <- walk (succC a) ] where
      walk p | p == b = []
             | otherwise = p : walk (succC p)
    succC p = let (s, e) = contourOf p in if p >= e then s else p + 1
    contourOf p =
      let ends = zEnds z
          (lo, hi) = bounds ends
          go c s | c > hi = (s, zN z - 1)
                 | p <= ends ! c = (s, ends ! c)
                 | otherwise = go (c + 1) (ends ! c + 1)
      in go lo 0

filterM' :: Monad m => (a -> m Bool) -> [a] -> m [a]
filterM' _ [] = return []
filterM' f (x : xs) = do
  k <- f x
  r <- filterM' f xs
  return (if k then x : r else r)

------------------------------------------------------------------------------
-- Sizes: fpgm and prep

data SizeState = SizeState
  { szCvt    :: !(UArray Int Int)
  , szStore  :: !(UArray Int Int)
  , szRegs   :: !(UArray Int Int)
  , szTwiCX, szTwiCY, szTwiOX, szTwiOY :: !(UArray Int Int)
  , szFuncs  :: !(IM.IntMap BS.ByteString)
  , szIdefs  :: !(IM.IntMap BS.ByteString)
  , szCtl    :: !Int
  , szPpemX, szPpemY :: !Int
  , szSx, szSy :: !Double
  , szFixX, szFixY :: !Int   -- 16.16: font units to 26.6, across and down
  , szScale  :: !Int         -- 16.16: the larger axis (the cvt's)
  }

prepare :: HintTables -> Double -> Double -> ST s (Maybe SizeState)
prepare t sx sy = do
  let maxp = htMaxp t
      nTwi = min maxTwilight (u16 maxp 16)
      nStore = min maxStorage (u16 maxp 18)
      cvtT = htCvt t
      nCvt = BS.length cvtT `div` 2
      upem = fromIntegral (htUpem t) :: Double
      ppemX = max 1 (round (sx * upem)) :: Int
      ppemY = max 1 (round (sy * upem)) :: Int
      -- FreeType's scales: with head flag 3 the ppem is a whole number and
      -- the scale is recomputed from it
      intPpem = testBit (htHeadFlags t) 3
      fixX | intPpem = divFix (ppemX * 64) (htUpem t)
           | otherwise = round (sx * 64 * 65536)
      fixY | intPpem = divFix (ppemY * 64) (htUpem t)
           | otherwise = round (sy * 64 * 65536)
      scale = if ppemX >= ppemY then fixX else fixY
  ex <- newEx nTwi nStore nCvt ppemX ppemY scale fixX fixY
  forM_ [0 .. nCvt - 1] $ \i -> writeArray (exCvt ex) i (mulFix (i16 cvtT (2 * i)) scale)
  resetGS ex
  wr ex rRange rangeFpgm
  ok1 <- run ex (htFpgm t)
  if not ok1 then return Nothing else do
    resetGS ex
    wr ex rRange rangePrep
    wr ex rSp 0
    ok2 <- run ex (htPrep t)
    if not ok2 then return Nothing else do
      -- what prep may not change (FreeType, after the MS rasterizer)
      forM_ [(rPvX, 0x4000), (rPvY, 0), (rFvX, 0x4000), (rFvY, 0), (rDvX, 0x4000), (rDvY, 0)
            , (rRp0, 0), (rRp1, 0), (rRp2, 0), (rZp0, 1), (rZp1, 1), (rZp2, 1), (rLoop, 1)] $
        uncurry (wr ex)
      computeFdotP ex
      cvt <- freeze (exCvt ex)
      store <- freeze (exStore ex)
      regs <- freeze (exR ex)
      let tw = exTwi ex
      tcx <- freeze (zCurX tw); tcy <- freeze (zCurY tw)
      tox <- freeze (zOrgX tw); toy <- freeze (zOrgY tw)
      fs <- readSTRef (exFuncs ex); is <- readSTRef (exIdefs ex)
      ctl <- rd ex rInstCtl
      return $ Just SizeState
        { szCvt = cvt, szStore = store, szRegs = regs
        , szTwiCX = tcx, szTwiCY = tcy, szTwiOX = tox, szTwiOY = toy
        , szFuncs = fs, szIdefs = is, szCtl = ctl
        , szPpemX = ppemX, szPpemY = ppemY, szSx = sx, szSy = sy
        , szFixX = fixX, szFixY = fixY, szScale = scale }

newEx :: Int -> Int -> Int -> Int -> Int -> Int -> Int -> Int -> ST s (Ex s)
newEx nTwi nStore nCvt ppemX ppemY scale fixX fixY = do
  regs <- newArray (0, nRegs - 1) 0
  stack <- newArray (0, maxStack - 1) 0
  cvt <- newArray (0, max 1 nCvt - 1) 0
  store <- newArray (0, max 1 nStore - 1) 0
  fs <- newSTRef IM.empty
  is <- newSTRef IM.empty
  twi <- newZone nTwi (listArray (0, -1) [])
  glyph <- newZone 0 (listArray (0, -1) []) >>= newSTRef
  ox <- newSTRef fixX; oy <- newSTRef fixY
  let ex = Ex regs stack cvt nCvt store nStore fs is twi glyph ppemX ppemY scale ox oy
  wr ex rFuel maxInstructions
  return ex

resetGS :: Ex s -> ST s ()
resetGS ex = do
  forM_ defaultGS (uncurry (wr ex))
  computeFdotP ex

------------------------------------------------------------------------------
-- Glyphs

-- A loaded glyph: unit points (x, y, on), hinted y per point (26.6), contour
-- ends, and its four phantom points' hinted positions.
data Loaded = Loaded
  { ldUnits :: [(Double, Double, Bool)]
  , ldCurY  :: [Int]
  , ldCurX  :: [Int]
  , ldEnds  :: [Int]
  }

hintGlyph :: HintTables -> SizeState -> Int -> ST s (Maybe [Contour])
hintGlyph t sz g = do
  r <- loadGlyph t sz 0 g
  return $ case r of
    Nothing -> Nothing
    Just (ld, _) ->
      let sy = 64 * szSy sz
          pts = [ (x, fromIntegral cy / sy, on) | ((x, _, on), cy) <- zip (ldUnits ld) (ldCurY ld) ]
      in Just (splitContours (ldEnds ld) pts)

-- Returns the glyph and the points it used from the budget.
loadGlyph :: HintTables -> SizeState -> Int -> Int -> ST s (Maybe (Loaded, Int))
loadGlyph t sz depth g
  | depth > maxCompositeDepth = return Nothing
  | otherwise = do
      let gb = htGlyph t g
          nC = i16 gb 0
      if BS.length gb < 10 then return (Just (Loaded [] [] [] [], 0))
      else if nC >= 0 then simple gb nC
      else composite gb
  where
    scX v = mulFix (round v) (szFixX sz)
    scY v = mulFix (round v) (szFixY sz)
    phantom = let xMin = i16 (htGlyph t g) 2
                  pp1 = fromIntegral (xMin - htLsb t g) :: Double
              in [ (pp1, 0, True), (pp1 + fromIntegral (htAdvance t g), 0, True)
                 , (0, fromIntegral pp3, True), (0, fromIntegral (pp3 - ah), True) ]
    (tsb, ah) = htVMetrics t g (i16 (htGlyph t g) 8)
    pp3 = tsb + i16 (htGlyph t g) 8

    simple gb nC = case decodeSimple gb nC of
      Nothing -> return Nothing
      Just (ends, pts, ins)
        | length pts > maxGlyphPoints -> return Nothing
        | otherwise -> do
            let orgX = map (\(x, _, _) -> scX x) (pts ++ phantom)
                orgY = map (\(_, y, _) -> scY y) (pts ++ phantom)
            res <- runGlyph t sz False ins ends (pts ++ phantom) orgX orgY orgX orgY True
            return $ case res of
              Nothing -> Nothing
              Just (cx, cy, ons) ->
                let n = length pts
                    units = zipWith (\(x, y, _) on -> (x, y, on)) pts ons
                in Just (Loaded units (take n cy) (take n cx) ends, n)

    composite gb = do
      let comps = components gb
      parts <- foldM (\acc c -> case acc of
                        Nothing -> return Nothing
                        Just (done, used) -> if used > maxGlyphPoints then return Nothing else do
                          r <- placeComponent done c
                          return (fmap (\(ld, u) -> (done ++ [ld], used + u)) r))
                     (Just ([], 0)) (fst comps)
      case parts of
        Nothing -> return Nothing
        Just (lds, used) -> do
          let units = concatMap ldUnits lds
              cys = concatMap ldCurY lds
              cxs = concatMap ldCurX lds
              ends = offsetEnds lds
              ins = snd comps
              n = length units
              all' = units ++ phantom
              pcx = cxs ++ map (\(x, _, _) -> scX x) phantom
              pcy = cys ++ map (\(_, y, _) -> scY y) phantom
          if BS.null ins then return (Just (Loaded units cys cxs ends, used)) else do
            res <- runGlyph t sz True ins ends all' pcx pcy pcx pcy False
            return $ case res of
              Nothing -> Just (Loaded units cys cxs ends, used)
              Just (cx, cy, ons) ->
                let units' = zipWith (\(x, y, _) on -> (x, y, on)) units ons
                in Just (Loaded units' (take n cy) (take n cx) ends, used)

    offsetEnds lds = go 0 lds
      where go _ [] = []
            go off (l : ls) = map (+ off) (ldEnds l) ++ go (off + length (ldUnits l)) ls

    -- Load, transform and place one component against what is placed so far.
    placeComponent done (flags, cg, a1, a2, (ma, mb, mc, md')) = do
      r <- loadGlyph t sz (depth + 1) cg
      case r of
        Nothing -> return Nothing
        Just (ld, used) -> do
          let xy = testBit flags 1
              tr (x, y) = (ma * x + mc * y, mb * x + md' * y)
              identity = ma == 1 && mb == 0 && mc == 0 && md' == 1
              units = [ let (x', y') = tr (x, y) in (x', y', on) | (x, y, on) <- ldUnits ld ]
              -- hinted points transformed in 26.6 (x is unhinted anyway)
              hint = [ if identity then (cx, cy)
                       else let (x', y') = tr (fromIntegral cx, fromIntegral cy) in (round x', round y')
                     | (cx, cy) <- zip (ldCurX ld) (ldCurY ld) ]
              prevU = concatMap ldUnits done
              prevH = concatMap (\l -> zip (ldCurX l) (ldCurY l)) done
              (dxU, dyU, dxH, dyH)
                | xy =
                    let (ox, oy) = if testBit flags 11 && not (testBit flags 12)
                                     then tr (fromIntegral a1, fromIntegral a2)
                                     else (fromIntegral a1, fromIntegral a2)
                        hx = scX ox; hy0 = scY oy
                        hy = if testBit flags 2 then pixRound hy0 else hy0
                    in (ox, oy, hx, hy)
                | otherwise = case (nth a1 prevU, nth a2 units, nth a1 prevH, nth a2 hint) of
                    (Just (px, py, _), Just (qx, qy, _), Just (phx, phy), Just (qhx, qhy)) ->
                      (px - qx, py - qy, phx - qhx, phy - qhy)
                    _ -> (0, 0, 0, 0)
              placedU = [ (x + dxU, y + dyU, on) | (x, y, on) <- units ]
              placedH = [ (x + dxH, y + dyH) | (x, y) <- hint ]
          return (Just (Loaded placedU (map snd placedH) (map fst placedH) (ldEnds ld), used + 1))

    nth i xs = if i >= 0 then case drop i xs of (v : _) -> Just v; [] -> Nothing else Nothing

-- The component records of a composite and its instructions.
components :: BS.ByteString -> ([(Int, Int, Int, Int, (Double, Double, Double, Double))], BS.ByteString)
components gb = loop 10 (0 :: Int) [] False
  where
    loop off count acc anyIns
      | count >= maxComponents || off + 4 > BS.length gb = (reverse acc, BS.empty)
      | otherwise =
          let flags = u16 gb off
              cg = u16 gb (off + 2)
              words' = testBit flags 0
              xy = testBit flags 1
              (a1, a2, o1)
                | words' && xy = (i16 gb (off + 4), i16 gb (off + 6), off + 8)
                | words'       = (u16 gb (off + 4), u16 gb (off + 6), off + 8)
                | xy           = (sb (u8 gb (off + 4)), sb (u8 gb (off + 5)), off + 6)
                | otherwise    = (u8 gb (off + 4), u8 gb (off + 5), off + 6)
              (m, o2)
                | testBit flags 3 = let s = f2dot14 gb o1 in ((s, 0, 0, s), o1 + 2)
                | testBit flags 6 = ((f2dot14 gb o1, 0, 0, f2dot14 gb (o1 + 2)), o1 + 4)
                | testBit flags 7 = ((f2dot14 gb o1, f2dot14 gb (o1 + 2), f2dot14 gb (o1 + 4), f2dot14 gb (o1 + 6)), o1 + 8)
                | otherwise = ((1, 0, 0, 1), o1)
              acc' = (flags, cg, a1, a2, m) : acc
              anyIns' = anyIns || testBit flags 8
          in if testBit flags 5 then loop o2 (count + 1) acc' anyIns'
             else (reverse acc', if anyIns' then BS.take (u16 gb o2) (BS.drop (o2 + 2) gb) else BS.empty)
    sb v = if v >= 128 then v - 256 else v

-- Run a glyph program over a zone of points (the last four phantom).
-- Returns the hinted (x, y) and on-curve flags of every point, or Nothing
-- when hinting is to be skipped for this glyph.
runGlyph :: HintTables -> SizeState -> Bool -> BS.ByteString -> [Int]
         -> [(Double, Double, Bool)] -> [Int] -> [Int] -> [Int] -> [Int] -> Bool
         -> ST s (Maybe ([Int], [Int], [Bool]))
runGlyph _ sz isComposite ins ends pts orgX orgY curX curY orusUnits = do
  let n = length pts
  if n == 0 || n > maxGlyphPoints + 4 then return Nothing else do
    ex <- newEx (snd (bounds (szTwiCX sz)) + 1) (U.rangeSize (bounds (szStore sz)))
                (U.rangeSize (bounds (szCvt sz))) (szPpemX sz) (szPpemY sz) (szScale sz) (szFixX sz) (szFixY sz)
    -- the size's state, copied
    copyInto (exR ex) (szRegs sz)
    copyInto (exCvt ex) (szCvt sz)
    copyInto (exStore ex) (szStore sz)
    let tw = exTwi ex
    copyInto (zCurX tw) (szTwiCX sz); copyInto (zCurY tw) (szTwiCY sz)
    copyInto (zOrgX tw) (szTwiOX sz); copyInto (zOrgY tw) (szTwiOY sz)
    writeSTRef (exFuncs ex) (szFuncs sz)
    writeSTRef (exIdefs ex) (szIdefs sz)
    when (szCtl sz .&. 2 /= 0) $ resetGS ex
    wr ex rFuel maxInstructions
    wr ex rSp 0
    wr ex rIupX 0; wr ex rIupY 0
    wr ex rComposite (fromEnum isComposite)
    wr ex rRange rangeGlyph
    let endsA = listArray (0, length ends - 1) ends :: UArray Int Int
    z <- newZone n endsA
    forM_ (zip4' [0 ..] pts orgX orgY) $ \(i, (ux, uy, on), ox, oy) -> do
      writeArray (zOrgX z) i ox; writeArray (zOrgY z) i oy
      writeArray (zOn z) i on
      writeArray (zOrusX z) i (if orusUnits then ux else fromIntegral ox)
      writeArray (zOrusY z) i (if orusUnits then uy else fromIntegral oy)
    forM_ (zip3 [0 ..] curX curY) $ \(i, x, y) -> do
      writeArray (zCurX z) i x; writeArray (zCurY z) i y
    -- org = cur before the program (FreeType); phantom points rounded
    forM_ [0 .. n - 1] $ \i -> do
      readArray (zCurX z) i >>= writeArray (zOrgX z) i
      readArray (zCurY z) i >>= writeArray (zOrgY z) i
    let rx i = readArray (zCurX z) i >>= writeArray (zCurX z) i . pixRound
        ry i = readArray (zCurY z) i >>= writeArray (zCurY z) i . pixRound
    rx (n - 4); rx (n - 3); ry (n - 2); ry (n - 1)
    writeSTRef (exGlyph ex) z
    -- orus in font units (simple glyphs), or already 26.6 (composites)
    unless orusUnits $ writeSTRef (exOrusX ex) 0 >> writeSTRef (exOrusY ex) 0
    unless (BS.null ins) $ do
      _ <- run ex ins           -- a failing glyph program keeps what it did
      return ()
    cx <- mapM (readArray (zCurX z)) [0 .. n - 1]
    cy <- mapM (readArray (zCurY z)) [0 .. n - 1]
    ons <- mapM (readArray (zOn z)) [0 .. n - 1]
    return (Just (cx, cy, ons))

copyInto :: STUArray s Int Int -> UArray Int Int -> ST s ()
copyInto dst src = do
  (lo, hi) <- getBounds dst
  let (slo, shi) = bounds src
  forM_ [max lo slo .. min hi shi] $ \i -> writeArray dst i (src ! i)

zip4' :: [a] -> [b] -> [c] -> [d] -> [(a, b, c, d)]
zip4' (a : as) (b : bs) (c : cs) (d : ds) = (a, b, c, d) : zip4' as bs cs ds
zip4' _ _ _ _ = []

