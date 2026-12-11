-- | The byte-level parser of the terminal emulator (plan 0046): a state
-- machine in the spirit of Paul Williams' DEC parser, fed UTF-8.
--
-- 'vtStep' turns bytes into 'VtOp's one at a time and never fails. The
-- parser state ('VtParser') carries everything a chunk boundary can cut: a
-- partial UTF-8 sequence, an unfinished escape, CSI parameters, an OSC
-- string. So feeding a stream in one piece or in any chunking gives the same
-- operations (a run of printable ASCII may be split in two, which means the
-- same thing).
--
-- Malformed UTF-8 becomes U+FFFD with the W3C "maximal subpart" rule.
-- Decoded C1 code points (U+0080..U+009F) act as C1 controls. SOS and PM
-- strings are swallowed without being stored. OSC strings are collected up
-- to 'maxOscBytes' (1 MiB, 'maxOsc52Bytes', for OSC 52), DCS and APC
-- strings (sixel pictures, kitty graphics commands, DECRQSS / XTGETTCAP
-- queries) up to 'maxGfxStrBytes', and any of them is dropped whole when
-- longer. Strings end at BEL (OSC only), ESC, CAN, SUB or the UTF-8 form of
-- C1 ST (C2 9C, which a valid stream cannot contain otherwise). CSI keeps at most 'maxParams' parameters, each clamped to
-- 65535, and 16 colon sub-parameters per parameter.
--
-- A string cut by the end of a chunk keeps copies of its pieces, never
-- slices of the chunk, and the pieces are merged as they arrive (each at
-- least twice the size of the next newer one), so a string fed a byte at a
-- time is O(log n) pieces and O(n log n) copying.
module Cmedit.Vt
  ( VtParser
  , groundParser
  , VtOp(..)
  , Param(..)
  , Step(..)
  , vtStep
  , paramAt
  , maxParams
  , maxOscBytes
  , maxOsc52Bytes
  , maxGfxStrBytes
  ) where

import qualified Data.ByteString as BS
import qualified Data.ByteString.Unsafe as BU
import Data.Bits ((.&.), (.|.), shiftL)
import Data.Word (Word8)

-- | One CSI parameter: its value (0 when empty) and the colon
-- sub-parameters after it (@38:2::10:20:30@ is @Param 38 [2,0,10,20,30]@).
data Param = Param {-# UNPACK #-} !Int ![Int]
  deriving (Eq, Show)

-- | What the parser recognised.
data VtOp
  = OpAscii {-# UNPACK #-} !Int {-# UNPACK #-} !Int
    -- ^ Printable ASCII (0x20..0x7E): the byte range [start, end) of the chunk passed to 'vtStep'.
  | OpChar {-# UNPACK #-} !Int
    -- ^ One printable code point from U+00A0 up (U+FFFD for malformed input).
  | OpCtl {-# UNPACK #-} !Int
    -- ^ A C0 control to execute (not ESC, CAN or SUB), or a C1 control (IND, NEL, HTS, RI ...).
  | OpEsc {-# UNPACK #-} !Int {-# UNPACK #-} !Int
    -- ^ ESC: intermediates (packed, first byte highest) and the final byte.
  | OpCsi {-# UNPACK #-} !Int {-# UNPACK #-} !Int {-# UNPACK #-} !Int ![Param]
    -- ^ CSI: private marker (@?@ @>@ @<@ @=@, or 0), intermediates (packed), final byte, parameters.
  | OpOsc !BS.ByteString !Bool
    -- ^ OSC content without its terminator (a copy), and True when BEL ended it rather than ST.
  | OpDcs !BS.ByteString
    -- ^ DCS content after @ESC P@ without its terminator (a copy): parameters,
    -- intermediates and final byte, then the data string.
  | OpApc !BS.ByteString
    -- ^ APC content after @ESC _@ without its terminator (a copy).
  deriving (Eq, Show)

-- | The result of one 'vtStep': an operation, the state after it and the
-- index of the next byte; or the chunk is used up.
data Step = Step !VtOp !VtParser {-# UNPACK #-} !Int | Done !VtParser

-- | The parser state between bytes (and between chunks).
data VtParser
  = PGround
  | PUtf8 {-# UNPACK #-} !Int {-# UNPACK #-} !Int {-# UNPACK #-} !Int {-# UNPACK #-} !Int
    -- code point so far, continuation bytes still needed, allowed range of the next byte
  | PEsc {-# UNPACK #-} !Int
    -- intermediates; -1 once there are too many (the sequence is ignored)
  | PCsi {-# UNPACK #-} !Int {-# UNPACK #-} !Int {-# UNPACK #-} !Int ![Int] ![Param]
         {-# UNPACK #-} !Int {-# UNPACK #-} !Int !Bool !Bool
    -- marker, intermediates, current number, current group (reversed),
    -- finished params (reversed), param count, sub-param count, any param
    -- byte seen, ignore
  | POsc {-# UNPACK #-} !Int ![BS.ByteString] {-# UNPACK #-} !Int {-# UNPACK #-} !Int !Bool
    -- string type (0 OSC, 1 DCS, 2 APC), pieces (reversed, copies), length,
    -- kind (0 unknown yet, 1 OSC 52, 2 other, 3 too long), the chunk ended
    -- on a C2 that may start C1 ST
  | PStr !Bool
    -- inside SOS / PM: everything up to ESC (or C1 ST) is
    -- swallowed; the chunk ended on a C2
  deriving (Eq, Show)

groundParser :: VtParser
groundParser = PGround

-- | At most this many CSI parameters are kept; the rest are parsed and dropped.
maxParams :: Int
maxParams = 32

-- | The longest OSC string kept, other than OSC 52.
maxOscBytes :: Int
maxOscBytes = 65536

-- | The longest OSC 52 (clipboard) string kept.
maxOsc52Bytes :: Int
maxOsc52Bytes = 1048576

-- | The longest DCS or APC string kept: a sixel picture arrives whole in one
-- DCS (a full-screen photo is a few MiB); kitty graphics commands come in
-- chunks of 4 KiB but a client may send one large command.
maxGfxStrBytes :: Int
maxGfxStrBytes = 32 * 1048576

-- | Parameter @k@ (0-based); @d@ when absent or 0.
paramAt :: Int -> Int -> [Param] -> Int
paramAt k d ps = case drop k ps of
  (Param v _ : _) | v /= 0 -> v
  _                        -> d
{-# INLINE paramAt #-}

-- | Parse from byte @i@ of the chunk until one operation is recognised or
-- the chunk ends.
vtStep :: VtParser -> BS.ByteString -> Int -> Step
vtStep p0 bs i0 = case p0 of
  PGround                 -> ground i0
  PUtf8 acc need lo hi    -> utf8 acc need lo hi i0
  PEsc it                 -> esc it i0
  PCsi m it cur grp ps n ns anyp ign -> csi m it cur grp ps n ns anyp ign i0
  POsc sk pcs len kind c2 -> osc sk pcs len kind c2 i0
  PStr c2                 -> str c2 i0
  where
    !len0 = BS.length bs
    at :: Int -> Word8
    at = BU.unsafeIndex bs
    {-# INLINE at #-}

    ground !i
      | i >= len0 = Done PGround
      | otherwise =
          let b = at i in
          if | b >= 0x20 && b < 0x7f -> Step (OpAscii i (asciiEnd (i + 1))) PGround (asciiEnd (i + 1))
             | b == 0x1b -> esc 0 (i + 1)
             | b < 0x20 -> if b == 0x18 || b == 0x1a then ground (i + 1)
                           else Step (OpCtl (fromIntegral b)) PGround (i + 1)
             | b == 0x7f -> ground (i + 1)
             | otherwise -> lead b (i + 1)

    asciiEnd !j
      | j < len0, let b = at j, b >= 0x20, b < 0x7f = asciiEnd (j + 1)
      | otherwise = j

    -- A UTF-8 lead byte; the allowed range of the second byte rules out
    -- overlong forms, surrogates and code points above U+10FFFF.
    lead :: Word8 -> Int -> Step
    lead b j
      | b < 0xc2  = bad j
      | b < 0xe0  = utf8 (w b .&. 0x1f) 1 0x80 0xbf j
      | b == 0xe0 = utf8 0 2 0xa0 0xbf j
      | b == 0xed = utf8 0xd 2 0x80 0x9f j
      | b < 0xf0  = utf8 (w b .&. 0x0f) 2 0x80 0xbf j
      | b == 0xf0 = utf8 0 3 0x90 0xbf j
      | b < 0xf4  = utf8 (w b .&. 0x07) 3 0x80 0xbf j
      | b == 0xf4 = utf8 4 3 0x80 0x8f j
      | otherwise = bad j

    bad j = Step (OpChar 0xfffd) PGround j

    utf8 !acc !need !lo !hi !i
      | i >= len0 = Done (PUtf8 acc need lo hi)
      | otherwise =
          let b = w (at i) in
          if b < lo || b > hi
            then bad i   -- the offending byte starts afresh
            else let acc' = (acc `shiftL` 6) .|. (b .&. 0x3f) in
                 if need == 1 then code acc' (i + 1)
                 else utf8 acc' (need - 1) 0x80 0xbf (i + 1)

    code !c !j
      | c >= 0x80 && c < 0xa0 = c1 c j
      | otherwise             = Step (OpChar c) PGround j

    c1 !c !j = case c of
      0x9b -> csi 0 0 0 [] [] 0 0 False False j
      0x9d -> osc 0 [] 0 0 False j
      0x90 -> osc 1 [] 0 2 False j
      0x98 -> str False j
      0x9e -> str False j
      0x9f -> osc 2 [] 0 2 False j
      0x9c -> ground j
      _    -> Step (OpCtl c) PGround j

    esc !it !i
      | i >= len0 = Done (PEsc it)
      | otherwise =
          let b = at i in
          if | b == 0x18 || b == 0x1a -> ground (i + 1)
             | b == 0x1b -> esc 0 (i + 1)
             | b < 0x20 -> Step (OpCtl (fromIntegral b)) (PEsc it) (i + 1)
             | b < 0x30 -> esc (if it < 0 || it > 0xff then -1 else (it `shiftL` 8) .|. w b) (i + 1)
             | b == 0x7f -> esc it (i + 1)
             | b >= 0x80 -> ground i
             | it == 0 && b == 0x5b -> csi 0 0 0 [] [] 0 0 False False (i + 1)   -- [
             | it == 0 && b == 0x5d -> osc 0 [] 0 0 False (i + 1)                -- ]
             | it == 0 && b == 0x50 -> osc 1 [] 0 2 False (i + 1)                -- P DCS
             | it == 0 && b == 0x5f -> osc 2 [] 0 2 False (i + 1)                -- _ APC
             | it == 0 && (b == 0x58 || b == 0x5e) -> str False (i + 1)          -- X ^
             | it < 0 -> ground (i + 1)
             | otherwise -> Step (OpEsc it (w b)) PGround (i + 1)

    csi :: Int -> Int -> Int -> [Int] -> [Param] -> Int -> Int -> Bool -> Bool -> Int -> Step
    csi !m !it !cur grp ps !n !ns !anyp !ign !i
      | i >= len0 = Done (PCsi m it cur grp ps n ns anyp ign)
      | otherwise =
          let b = at i
              ign' = ign || it /= 0
          in if | b >= 0x30 && b <= 0x39 ->
                    csi m it (min 65535 (cur * 10 + w b - 0x30)) grp ps n ns True ign' (i + 1)
                | b == 0x3b ->
                    let ps' = if n < maxParams then group cur grp : ps else ps
                    in csi m it 0 [] ps' (n + 1) 0 True ign' (i + 1)
                | b == 0x3a ->
                    if ns < 16 then csi m it 0 (cur : grp) ps n (ns + 1) True ign' (i + 1)
                    else csi m it 0 grp ps n ns True ign' (i + 1)
                | b >= 0x3c && b <= 0x3f ->
                    if m == 0 && not anyp && it == 0 then csi (w b) it cur grp ps n ns anyp ign (i + 1)
                    else csi m it cur grp ps n ns anyp True (i + 1)
                | b >= 0x20 && b < 0x30 ->
                    if it > 0xff then csi m it cur grp ps n ns anyp True (i + 1)
                    else csi m ((it `shiftL` 8) .|. w b) cur grp ps n ns anyp ign (i + 1)
                | b >= 0x40 && b < 0x7f ->
                    if ign then ground (i + 1)
                    else let ps' | not anyp     = []
                                 | n < maxParams = reverse (group cur grp : ps)
                                 | otherwise     = reverse ps
                         in Step (OpCsi m it (w b) ps') PGround (i + 1)
                | b == 0x1b -> esc 0 (i + 1)
                | b == 0x18 || b == 0x1a -> ground (i + 1)
                | b < 0x20 -> Step (OpCtl (fromIntegral b)) (PCsi m it cur grp ps n ns anyp ign) (i + 1)
                | b == 0x7f -> csi m it cur grp ps n ns anyp ign (i + 1)
                | otherwise -> ground i

    group cur grp = case reverse (cur : grp) of
      (v : subs) -> Param v subs
      []         -> Param 0 []

    -- OSC, DCS and APC strings (sk 0, 1, 2) share this state; only an
    -- OSC ends at BEL.
    osc !sk pcs !len !kind !c2 !i
      | c2 = if | i >= len0 -> Done (POsc sk pcs len kind True)
                | at i == 0x9c -> finishOsc sk pcs kind False PGround (i + 1)
                | otherwise -> let (pcs', len', kind') = addPiece sk pcs len kind c2Piece
                               in osc sk pcs' len' kind' False i
      | i >= len0 = Done (POsc sk pcs len kind False)
      | otherwise =
          let j = oscEnd (sk == 0) i
              piece = BU.unsafeTake (j - i) (BU.unsafeDrop i bs)
              (pcs', _, kind') = addPiece sk pcs len kind piece
              -- the chunk ends inside the string: keep a copy, not the chunk
              held c2' = let !copied = BS.copy piece
                             (kp, kl, kk) = addPiece sk pcs len kind copied
                         in Done (POsc sk (compact kp) kl kk c2')
          in if j >= len0 then held False
             else let b = at j in
                  if | b == 0x07 -> finishOsc sk pcs' kind' True PGround (j + 1)
                     | b == 0x1b -> finishOsc sk pcs' kind' False (PEsc 0) (j + 1)
                     | b == 0xc2 -> if j + 1 >= len0 then held True
                                    else finishOsc sk pcs' kind' False PGround (j + 2)   -- C1 ST
                     | otherwise -> ground (j + 1)   -- CAN / SUB abort

    -- up to BEL (OSC only), ESC, CAN, SUB, C1 ST (C2 9C) or a C2 that ends the chunk
    oscEnd !belEnds !j
      | j < len0, let b = at j, b /= 0x07 || not belEnds, b /= 0x1b, b /= 0x18, b /= 0x1a
      , b /= 0xc2 || (j + 1 < len0 && at (j + 1) /= 0x9c) = oscEnd belEnds (j + 1)
      | otherwise = j

    addPiece sk pcs len kind piece
      | BS.null piece || kind == 3 = (pcs, len, kind)
      | otherwise =
          let len' = len + BS.length piece
              pcs' = piece : pcs
              kind' | kind /= 0 || len' < 3 = kind
                    | BS.take 3 (BS.concat (reverse pcs')) == "52;" = 1
                    | otherwise = 2
              cap | sk /= 0 = maxGfxStrBytes
                  | kind' == 1 = maxOsc52Bytes
                  | otherwise = maxOscBytes
          in if len' > cap then ([], 0, 3) else (pcs', len', kind')

    finishOsc sk pcs kind bel next j
      | kind == 3 = continueIn next j
      | otherwise =
          let !body = BS.copy (BS.concat (reverse pcs))
              op = case sk of
                0 -> OpOsc body bel
                1 -> OpDcs body
                _ -> OpApc body
          in Step op next j

    continueIn next j = case next of
      PEsc it -> esc it j
      _       -> ground j

    str !c2 !i
      | c2 = if | i >= len0 -> Done (PStr True)
                | at i == 0x9c -> ground (i + 1)
                | otherwise -> str False i
      | i >= len0 = Done (PStr False)
      | otherwise = case at i of
          0x1b -> esc 0 (i + 1)
          0x18 -> ground (i + 1)
          0x1a -> ground (i + 1)
          0xc2 | i + 1 >= len0 -> Done (PStr True)
               | at (i + 1) == 0x9c -> ground (i + 2)   -- C1 ST
          _    -> str False (i + 1)

    w :: Word8 -> Int
    w = fromIntegral
    {-# INLINE w #-}

-- | A C2 held back at a chunk end that did not start C1 ST after all.
c2Piece :: BS.ByteString
c2Piece = BS.singleton 0xc2
{-# NOINLINE c2Piece #-}

-- | Merge the newest pieces while one is at least half the size of the one
-- before it: sizes then at least double down the list.
compact :: [BS.ByteString] -> [BS.ByteString]
compact (p : q : rest)
  | 2 * BS.length p >= BS.length q = let !m = BS.append q p in compact (m : rest)
compact pcs = pcs
