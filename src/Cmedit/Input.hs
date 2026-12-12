{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | A hand-written input decoder. Raw bytes from the tty are turned into
-- 'Key' events: printable UTF-8, Ctrl/Alt combinations, arrow and editing
-- keys with xterm modifier encodings, function keys, SGR mouse reports and
-- bracketed paste. A lone ESC is disambiguated from an escape sequence with a
-- short read timeout.
module Cmedit.Input
  ( ByteSource(..)
  , mkHandleSource
  , stretchWaits
  , xferEscWaitMs
  , nextKey
  , PixelMouse(..)
  , pixelMouseOff
  , pixelMouseStep
  ) where

import Control.Exception (SomeException, catch)
import Data.Bits ((.&.))
import Data.Char (chr, isDigit, ord)
import Text.Read (readMaybe)
import Data.IORef
import Data.List (isSuffixOf)
import Data.Word (Word8)
import System.IO (Handle, hWaitForInput)
import qualified Data.ByteString as BS
import Data.ByteString.Builder (Builder, byteString, toLazyByteString)
import qualified Data.ByteString.Lazy as BL
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TEE

import Cmedit.Caps (parseOscColor, parseOscPalette)
import Cmedit.Types

-- | A byte stream with timeout-bounded reads, used by the parser to tell
-- @ESC@-the-key from @ESC@-the-sequence-prefix.
data ByteSource = ByteSource
  { srcNext        :: IO (Maybe Word8)        -- ^ Block for the next byte (Nothing on EOF).
  , srcNextTimeout :: Int -> IO (Maybe Word8) -- ^ Wait at most N ms for a byte.
  , srcChunk       :: IO BS.ByteString        -- ^ Whatever is buffered, or one fresh read; empty on EOF. Bulk path for paste payloads.
  , srcPushBack    :: BS.ByteString -> IO ()  -- ^ Return unconsumed bytes to the front of the stream.
  }

-- How long to wait for a byte after ESC before deciding it was a bare Esc.
escDelayMs :: Int
escDelayMs = 25

-- Per-byte timeout while consuming an OSC/DCS/APC reply payload; generous,
-- but bounded so a malformed reply can never wedge the parser.
stringSeqDelayMs :: Int
stringSeqDelayMs = 50

-- Longest OSC/DCS/APC payload we will buffer before giving up on it.
maxStringSeqBytes :: Int
maxStringSeqBytes = 8192

-- | Build a 'ByteSource' over a 'Handle' (typically stdin). Bytes are read in
-- chunks into an internal buffer for efficiency; timeouts use 'hWaitForInput'.
mkHandleSource :: Handle -> IO ByteSource
mkHandleSource h = do
  ref <- newIORef BS.empty
  let fill :: IO Bool
      fill = do
        chunk <- BS.hGetSome h 4096
        if BS.null chunk
          then pure False
          else do modifyIORef' ref (<> chunk); pure True
      next :: IO (Maybe Word8)
      next = do
        pend <- readIORef ref
        case BS.uncons pend of
          Just (b, rest) -> writeIORef ref rest >> pure (Just b)
          Nothing -> do
            ok <- fill
            if ok then next else pure Nothing
      nextTO :: Int -> IO (Maybe Word8)
      nextTO ms = do
        pend <- readIORef ref
        case BS.uncons pend of
          Just (b, rest) -> writeIORef ref rest >> pure (Just b)
          Nothing -> do
            ready <- hWaitForInput h ms `catch` \(_ :: SomeException) -> pure False
            if ready then next else pure Nothing
      -- Hand over everything buffered at once (refilling first if empty). The
      -- byte-at-a-time path costs an IORef round trip and a boxed Word8 per
      -- byte, which is fine for keystrokes and ruinous for a megabyte paste.
      chunk :: IO BS.ByteString
      chunk = do
        pend <- readIORef ref
        if not (BS.null pend)
          then writeIORef ref BS.empty >> pure pend
          else do
            ok <- fill
            if ok then do { p <- readIORef ref; writeIORef ref BS.empty; pure p }
                  else pure BS.empty
      pushBack :: BS.ByteString -> IO ()
      pushBack bs
        | BS.null bs = pure ()
        | otherwise  = modifyIORef' ref (bs <>)
  pure (ByteSource next nextTO chunk pushBack)

-- | The source with every short inter-byte wait lengthened to at least
-- @ms@ while @slow@ says so. A file transfer (plan 0051) streams replies
-- that start with ESC: over ssh a stall right after one ESC would read as
-- the Esc key (cancelling the transfer) followed by kilobytes of base64
-- typed into the document. While a session is live the Esc key is
-- answered a fraction of a second later instead; the bulk read of a reply
-- has waits of its own, longer already.
stretchWaits :: IO Bool -> Int -> ByteSource -> ByteSource
stretchWaits slow ms src = src
  { srcNextTimeout = \t -> do
      s <- slow
      srcNextTimeout src (if s then max t ms else t) }

-- | The ESC-introducer (and @5113;@ prefix) wait while a transfer is live.
xferEscWaitMs :: Int
xferEscWaitMs = 250

-- | Read and decode a single key event. Blocks until at least one byte is
-- available. Returns 'KUnknown' @[]@ to signal end-of-input.
nextKey :: ByteSource -> IO Key
nextKey src = do
  mb <- srcNext src
  case mb of
    Nothing -> pure (KUnknown [])     -- EOF sentinel
    Just w  -> decodeByte src w

decodeByte :: ByteSource -> Word8 -> IO Key
decodeByte src w
  | w == 0x1b = decodeEsc src
  | w == 0x0d || w == 0x0a = pure KEnter
  | w == 0x09 = pure KTab
  | w == 0x7f = pure KBackspace            -- DEL: plain Backspace
  -- 0x08 (BS / Ctrl-H) is left to fall through to KCtrlChar 'h', which many
  -- terminals send for Ctrl+Backspace (handled as delete-word-left).
  | w == 0x00 = pure (KCtrlChar ' ')          -- Ctrl-Space / NUL
  | w >= 0x01 && w <= 0x1a = pure (KCtrlChar (chr (fromIntegral w + 0x60)))  -- ^A..^Z
  | w >= 0x1c && w <= 0x1f = pure (KCtrlChar (chr (fromIntegral w + 0x40)))  -- ^\ ^] ^^ ^_
  | w < 0x80  = pure (KChar (chr (fromIntegral w)))
  | otherwise = KChar <$> decodeUtf8Lead src w

-- ESC has been consumed: decide between bare Esc, Alt+key, or a CSI/SS3
-- escape sequence. The OSC/DCS/APC introducers double as legacy Alt+]/P/_
-- encodings; 'parseStringSeq' disambiguates by whether payload bytes follow.
decodeEsc :: ByteSource -> IO Key
decodeEsc src = do
  mb <- srcNextTimeout src escDelayMs
  case mb of
    Nothing -> pure KEsc                  -- nothing followed -> the Esc key
    Just c
      | c == fromIntegral (fromEnum '[') -> parseCSI src
      | c == fromIntegral (fromEnum 'O') -> parseSS3 src
      | c == fromIntegral (fromEnum ']') -> parseStringSeq src ']'
      | c == fromIntegral (fromEnum 'P') -> parseStringSeq src 'P'
      | c == fromIntegral (fromEnum '_') -> parseStringSeq src '_'
      -- ESC ESC: the first is the Esc key, and the second starts whatever
      -- comes next (pushed back, not dropped: Esc pressed just as a
      -- terminal reply arrives must not turn the reply into typed keys).
      | c == 0x1b -> srcPushBack src (BS.singleton 0x1b) >> pure KEsc
      | c == 0x7f || c == 0x08 -> pure (KAltChar '\DEL')  -- Alt+Backspace
      | c >= 0x01 && c <= 0x1a -> pure (KAltChar (chr (fromIntegral c + 0x60)))
      | c < 0x80  -> pure (KAltChar (chr (fromIntegral c)))
      | otherwise -> KAltChar <$> decodeUtf8Lead src c

-- Parse the body of a CSI sequence (ESC [ already consumed).
parseCSI :: ByteSource -> IO Key
parseCSI src = do
  bs <- readSeq src []
  case bs of
    [] -> pure (KUnknown [0x1b, fromIntegral (fromEnum '[')])
    _  ->
      let final = last bs
          body  = init bs
      in if not (null body) && head body == fromIntegral (fromEnum '<')
           then pure (parseMouse (tail body) final)
           else case interpretCSI body final of
                  CsiPasteStart -> readPaste src
                  CsiKey k      -> pure k

-- Parse an OSC (ESC ]), DCS (ESC P) or APC (ESC _) string sequence: a payload
-- terminated by ST (ESC \) or, for OSC, BEL. These only arrive as replies to
-- the driver's startup queries, so an introducer with *no* payload byte inside
-- the ESC timeout is decoded as the legacy Alt+intro key instead. The payload
-- read is byte-timeout-bounded and length-capped so a malformed reply can
-- never wedge the parser; anything unrecognised comes back as a (non-empty)
-- 'KUnknown', which the editor ignores.
parseStringSeq :: ByteSource -> Char -> IO Key
parseStringSeq src intro = do
  mb <- srcNextTimeout src escDelayMs
  case mb of
    Nothing -> pure (KAltChar intro)
    -- OSC 5113 (kitty file transfer) replies are long and frequent: they
    -- take a bulk path of their own ('parseXferReply'). Anything else that
    -- starts with 5 goes on as before.
    Just 0x35 | intro == ']' -> xferPrefix [0x35] [0x31, 0x31, 0x33, 0x3b]
    Just b0 -> go [b0]
  where
    xferPrefix acc [] = parseXferReply src >>= \r -> pure (maybe (unknown acc) (KReply . TrFileTransfer) r)
    xferPrefix acc (want : more) = do
      mb <- srcNextTimeout src stringSeqDelayMs
      case mb of
        Nothing -> pure (unknown acc)
        Just b | b == want -> xferPrefix (b : acc) more
               | otherwise -> srcPushBack src (BS.singleton b) >> go acc
    go acc
      | length acc > maxStringSeqBytes = pure (unknown acc)
      | otherwise = do
          mb <- srcNextTimeout src stringSeqDelayMs
          case mb of
            Nothing -> pure (unknown acc)
            Just 0x07 | intro == ']' -> pure (interpret acc)   -- BEL terminator
            Just 0x1b -> do
              mb2 <- srcNextTimeout src stringSeqDelayMs
              case mb2 of
                Just 0x5c -> pure (interpret acc)              -- ESC \ (ST)
                Just b    -> go (b : 0x1b : acc)
                Nothing   -> pure (unknown acc)
            Just b -> go (b : acc)
    unknown acc = KUnknown (0x1b : fromIntegral (fromEnum intro) : reverse acc)
    interpret acc =
      let s = map (chr . fromIntegral) (reverse acc)
      in case intro of
           ']' -> case break (== ';') s of
                    -- OSC 11 colour report: "11;rgb:RRRR/GGGG/BBBB".
                    ("11", ';' : val) ->
                      maybe (unknown' s) (\(r, g, b) -> KReply (TrBgColor r g b))
                            (parseOscColor val)
                    -- OSC 4 palette report: "4;idx;rgb:RRRR/GGGG/BBBB" (idx 0..15).
                    ("4", ';' : rest) ->
                      maybe (unknown' s) (\(idx, r, g, b) -> KReply (TrPaletteColor idx r g b))
                            (parseOscPalette rest)
                    _ -> unknown' s
           -- XTVERSION reply: DCS > | name/version ST.
           'P' -> case s of
                    ('>' : '|' : v) -> KReply (TrTermVersion v)
                    _               -> unknown' s
           -- Kitty graphics probe reply: APC G i=<id>[,...];OK ST (or error).
           -- Dispatch on the query id so each probe (i=31 graphics, i=32 local
           -- shm/temp transport, i=33 zlib compression) stays independent and
           -- an error from one probe never clobbers another.
           '_' -> case s of
                    ('G' : rest) -> parseKittyReply (unknown' s) rest
                    _            -> unknown' s
           _   -> unknown' s
      where unknown' str = KUnknown (0x1b : fromIntegral (fromEnum intro)
                                       : map (fromIntegral . fromEnum) str)


-- | The payload of an OSC 5113 reply, @5113;@ already consumed: everything up
-- to ST (ESC \\) or BEL, read in bulk (a data reply is ~5.5 KB and a transfer
-- brings hundreds a second, so the byte-at-a-time path would be the
-- bottleneck). Bounded: a payload past 'xferReplyMax' is read to its end and
-- dropped ('Nothing'), and a stall of 'xferByteDelayMs' ends it the same way;
-- an ESC that does not start ST ends it too and is left for the next key.
parseXferReply :: ByteSource -> IO (Maybe BS.ByteString)
parseXferReply src = loop [] 0
  where
    done acc = Just (BS.copy (BS.concat (reverse acc)))
    loop acc len = do
      mb <- srcNextTimeout src xferByteDelayMs
      case mb of
        Nothing -> pure Nothing
        Just b -> do
          -- put the byte back so the bulk read returns at once
          srcPushBack src (BS.singleton b)
          c <- srcChunk src
          case BS.findIndex (\w -> w == 0x07 || w == 0x1b) c of
            Nothing -> loop (keep acc len c) (len + BS.length c)
            Just i -> do
              let body = BS.take i c
                  acc' = keep acc len body
                  len' = len + i
                  over = len' > xferReplyMax
              if BS.index c i == 0x07
                then do srcPushBack src (BS.drop (i + 1) c)
                        pure (if over then Nothing else done acc')
                else do
                  -- ESC: ST only when a backslash follows
                  nxt <- if i + 1 < BS.length c
                           then do srcPushBack src (BS.drop (i + 1) c); srcNextTimeout src xferByteDelayMs
                           else srcNextTimeout src xferByteDelayMs
                  case nxt of
                    Just 0x5c -> pure (if over then Nothing else done acc')
                    Just w    -> srcPushBack src (BS.pack [0x1b, w]) >> pure Nothing
                    Nothing   -> srcPushBack src (BS.singleton 0x1b) >> pure Nothing
    -- past the cap the bytes are counted but not kept
    keep acc len c
      | len + BS.length c > xferReplyMax = acc
      | otherwise = c : acc

-- | Longest OSC 5113 payload kept ('Cmedit.FileXfer.maxXfcPayload').
xferReplyMax :: Int
xferReplyMax = 65536

-- | Per-wait timeout inside an OSC 5113 payload: long, because over ssh a
-- reply can arrive in pieces, and the rest of a payload cut short would be
-- read as typing.
xferByteDelayMs :: Int
xferByteDelayMs = 3000

-- Parse a kitty graphics protocol reply payload (after the leading 'G').
-- Format: @<k=v,k=v,...>;<message>@ where @message@ is @OK@ on success.
parseKittyReply :: Key -> String -> Key
parseKittyReply fallback rest =
  let (ctrl, msg) = break (== ';') rest
      ok = msg == ";OK"
      parts = splitComma ctrl
      findId [] = Nothing
      findId (kv : kvs) = case kv of
        ('i' : '=' : ds) | not (null ds), all isDigit ds -> readMaybe ds :: Maybe Int
        _ -> findId kvs
  in case findId parts of
       Just 31 -> KReply (TrKittyGfx ok)
       Just 32 -> KReply (TrKittyShm ok)
       Just 33 -> KReply (TrKittyZlib ok)
       _       -> fallback
  where
    splitComma xs = case break (== ',') xs of
      (a, ',' : b) -> a : splitComma b
      (a, _)       -> [a]

-- Parse an SS3 sequence (ESC O already consumed): function keys F1..F4 and
-- application-mode cursor keys.
parseSS3 :: ByteSource -> IO Key
parseSS3 src = do
  mb <- srcNext src
  case mb of
    Nothing -> pure KEsc
    Just c -> pure $ case chr (fromIntegral c) of
      'P' -> KFn 1 noMods
      'Q' -> KFn 2 noMods
      'R' -> KFn 3 noMods
      'S' -> KFn 4 noMods
      'A' -> KArrow DUp noMods
      'B' -> KArrow DDown noMods
      'C' -> KArrow DRight noMods
      'D' -> KArrow DLeft noMods
      'H' -> KHome noMods
      'F' -> KEnd noMods
      _   -> KUnknown [0x1b, fromIntegral (fromEnum 'O'), c]

-- Read CSI bytes up to and including the final byte (0x40..0x7e). Capped to
-- avoid blocking forever on a malformed stream.
readSeq :: ByteSource -> [Word8] -> IO [Word8]
readSeq src acc
  | length acc > 48 = pure (reverse acc)
  | otherwise = do
      mb <- srcNext src
      case mb of
        Nothing -> pure (reverse acc)
        Just b
          | b >= 0x40 && b <= 0x7e -> pure (reverse (b : acc))
          | otherwise              -> readSeq src (b : acc)

data CsiResult = CsiKey Key | CsiPasteStart

interpretCSI :: [Word8] -> Word8 -> CsiResult
interpretCSI body final =
  let s      = map (chr . fromIntegral) body
      params = parseParams s
      m       = modsFromParam (paramAt 2 1 params)
      -- A '?'-prefixed body marks a reply to one of our private queries
      -- (DECXCPR, DA1); it can never be a keypress.
      private = take 1 s == "?"
  in case chr (fromIntegral final) of
       'A' -> CsiKey (KArrow DUp m)
       'B' -> CsiKey (KArrow DDown m)
       'C' -> CsiKey (KArrow DRight m)
       'D' -> CsiKey (KArrow DLeft m)
       'H' -> CsiKey (KHome m)
       'F' -> CsiKey (KEnd m)
       'Z' -> CsiKey KBackTab
       'I' -> CsiKey (KFocus True)    -- terminal focus-in (CSI ?1004h reporting)
       'O' -> CsiKey (KFocus False)   -- terminal focus-out
       'P' -> CsiKey (KFn 1 m)
       'Q' -> CsiKey (KFn 2 m)
       -- DECXCPR reply (CSI ? row;col R) vs modified F3 (xterm CSI 1;mods R):
       -- the '?' prefix keeps the REP probe's answer out of the key stream.
       'R' | private   -> CsiKey (KReply (TrCursorPos (paramAt 1 1 params) (paramAt 2 1 params)))
           | otherwise -> CsiKey (KFn 3 m)
       -- Primary device attributes reply (CSI ? .. c).
       'c' | private   -> CsiKey (KReply (TrDA1 params))
           | otherwise -> CsiKey (KUnknown (0x1b : fromIntegral (fromEnum '[') : body ++ [final]))
       -- DECRPM reply to a private-mode DECRQM query: CSI ? mode ; state $ y
       -- (the '$' is an intermediate byte, so it ends the body).
       'y' | private, last s == '$', (mode : st : _) <- params
           -> CsiKey (KReply (TrDecrqm mode st))
       -- XTWINOPS replies: CSI 4;h;w t (text area px), CSI 6;h;w t (cell px).
       't' -> case params of
                (4 : h : w : _) -> CsiKey (KReply (TrTextPx h w))
                (6 : h : w : _) -> CsiKey (KReply (TrCellPx h w))
                _ -> CsiKey (KUnknown (0x1b : fromIntegral (fromEnum '[') : body ++ [final]))
       'S' -> CsiKey (KFn 4 m)
       -- CSI u (Kitty / fixterms): CSI code ; mods u
       -- Kitty keyboard protocol query reply (CSI ? flags u).
       'u' | private   -> CsiKey (KReply (TrKittyKeys (paramAt 1 0 params)))
           | otherwise -> CsiKey (otherKey (paramAt 1 0 params) m)
       '~' -> case paramAt 1 0 params of
                200 -> CsiPasteStart
                -- xterm modifyOtherKeys: CSI 27 ; mods ; code ~
                27  -> CsiKey (otherKey (paramAt 3 0 params) (modsFromParam (paramAt 2 1 params)))
                n   -> CsiKey (tildeKey n m)
       _   -> CsiKey (KUnknown (0x1b : fromIntegral (fromEnum '[') : body ++ [final]))

-- A key reported by its character code + modifiers (CSI u and the xterm
-- modifyOtherKeys CSI 27;mods;code ~ form). Used both for Enter (so a modified
-- Enter is distinguishable from a plain one) and for the disambiguated keys the
-- Kitty keyboard protocol emits once we enable it, so it must map Ctrl/Alt
-- combos back to the same keys their legacy bytes would have produced.
otherKey :: Int -> Mods -> Key
otherKey code m
  -- Kitty reports numpad keys with distinct "KP_*" functional codes in the
  -- 57399..57427 block. Fold them onto the same keys their non-numpad twins
  -- produce (Enter, digits, arrows, Home/End/…), or they land as PUA chars.
  | Just c <- kittyNumpadChar code               = go (ord c)
  | Just k <- kittyNumpadKey  code m             = k
  | otherwise                                    = go code
  where
    modified = hasShift m || hasCtrl m || hasAlt m
    go c
      | c == 13 || c == 10                       = if modified then KModEnter else KEnter
      | c == 9 && hasCtrl m && not (hasShift m || hasAlt m) = KCtrlTab
      | c == 9                                   = if hasShift m then KBackTab else KTab
      | c == 27                                  = KEsc
      | c == 8 || c == 127                       = if hasAlt m then KAltChar '\DEL' else KBackspace
      -- Ctrl+Shift+letter (needs the Kitty protocol; legacy bytes can't express
      -- it): report it distinctly so workspace-wide Find/Replace (Ctrl+Shift+F/H)
      -- can be told apart from the in-file Ctrl+F/H. Handle both the shifted
      -- (upper) and unshifted (lower) key-code forms terminals may send.
      | hasCtrl m && hasShift m && c >= 0x41 && c <= 0x5a = KCtrlShiftChar (chr (c + 0x20))
      | hasCtrl m && hasShift m && c >= 0x61 && c <= 0x7a = KCtrlShiftChar (chr c)
      -- Ctrl+Shift+` (a new terminal), whether the terminal reports the
      -- unshifted key or the shifted '~'.
      | hasCtrl m && hasShift m && (c == 0x60 || c == 0x7e) = KCtrlShiftChar '`'
      | hasCtrl m && c >= 0x41 && c <= 0x5a      = KCtrlChar (chr (c + 0x20))   -- Ctrl+A..Z
      | hasCtrl m && c >= 0x61 && c <= 0x7a      = KCtrlChar (chr c)            -- Ctrl+a..z
      -- Ctrl+punctuation (e.g. Ctrl+/ for toggle-comment): legacy bytes fold
      -- these into the C0 range, so map the disambiguated form to the same KCtrlChar.
      | hasCtrl m && c >= 0x20 && c <  0x7f      = KCtrlChar (chr c)
      -- Alt+Shift+letter: legacy terminals send ESC and the capital (the
      -- folder view's Alt+Shift+S reverses its order); kitty reports the
      -- lower-case key with Shift in the modifiers.
      | hasAlt m && hasShift m && c >= 0x61 && c <= 0x7a = KAltChar (chr (c - 0x20))
      | hasAlt  m && c >= 0x20 && c <  0x7f      = KAltChar (chr c)             -- Alt+printable
      -- (bounded: 'chr' throws past the last code point, and a key code is
      -- whatever number the byte stream says it is)
      | c >= 0x20 && c <= 0x10FFFF               = KChar (chr c)
      | otherwise                                = KUnknown [fromIntegral (c .&. 0xff), 0x75]

-- Kitty functional codes for numpad keys that have an obvious printable twin:
-- digits, decimal separator, arithmetic, '=', ',', and Enter. Return the char
-- that the non-numpad key would have carried so 'otherKey' can decode them
-- identically (Ctrl/Alt combos and plain Enter behave the same way as the
-- top-row keys). See https://sw.kovidgoyal.net/kitty/keyboard-protocol/.
kittyNumpadChar :: Int -> Maybe Char
kittyNumpadChar c = case c of
  57399 -> Just '0'
  57400 -> Just '1'
  57401 -> Just '2'
  57402 -> Just '3'
  57403 -> Just '4'
  57404 -> Just '5'
  57405 -> Just '6'
  57406 -> Just '7'
  57407 -> Just '8'
  57408 -> Just '9'
  57409 -> Just '.'
  57410 -> Just '/'
  57411 -> Just '*'
  57412 -> Just '-'
  57413 -> Just '+'
  57414 -> Just '\r'   -- KP_ENTER -> Enter
  57415 -> Just '='
  57416 -> Just ','
  _     -> Nothing

-- Kitty functional codes for numpad navigation keys (arrows, Home/End,
-- PageUp/PageDown, Insert/Delete, KP_5-as-Begin). Modifiers pass through so
-- Shift+numpad-Right still selects, etc.
kittyNumpadKey :: Int -> Mods -> Maybe Key
kittyNumpadKey c m = case c of
  57417 -> Just (KArrow DLeft  m)
  57418 -> Just (KArrow DRight m)
  57419 -> Just (KArrow DUp    m)
  57420 -> Just (KArrow DDown  m)
  57421 -> Just (KPageUp   m)
  57422 -> Just (KPageDown m)
  57423 -> Just (KHome     m)
  57424 -> Just (KEnd      m)
  57425 -> Just (KInsert   m)
  57426 -> Just (KDelete   m)
  57427 -> Just (KHome     m)   -- KP_BEGIN (numpad 5 with NumLock off): treat as Home.
  _     -> Nothing

-- The ESC [ n ~ family.
tildeKey :: Int -> Mods -> Key
tildeKey n m = case n of
  1  -> KHome m
  2  -> KInsert m
  3  -> KDelete m
  4  -> KEnd m
  5  -> KPageUp m
  6  -> KPageDown m
  7  -> KHome m
  8  -> KEnd m
  11 -> KFn 1 m
  12 -> KFn 2 m
  13 -> KFn 3 m
  14 -> KFn 4 m
  15 -> KFn 5 m
  17 -> KFn 6 m
  18 -> KFn 7 m
  19 -> KFn 8 m
  20 -> KFn 9 m
  21 -> KFn 10 m
  23 -> KFn 11 m
  24 -> KFn 12 m
  -- A non-empty payload: KUnknown [] is reserved as the EOF sentinel, so an
  -- unrecognised tilde sequence must never collapse to it (that would quit).
  _  -> KUnknown [fromIntegral (n .&. 0xff), 0x7e]

-- SGR mouse: body is "b;x;y" (with the leading '<' already stripped) and the
-- final byte is 'M' (press/motion) or 'm' (release).
parseMouse :: [Word8] -> Word8 -> Key
parseMouse body final =
  let s        = map (chr . fromIntegral) body
      params   = parseParams s
      cb       = paramAt 1 0 params
      x        = paramAt 2 1 params
      y        = paramAt 3 1 params
      pressed  = final == fromIntegral (fromEnum 'M')
      drag     = (cb .&. 0x20) /= 0
      wheel    = (cb .&. 0x40) /= 0
      base     = cb .&. 0x03
      button
        -- 128..131 are the extra buttons: 8 (back) and 9 (forward) are
        -- the navigation history's; the other two, and motion with any of
        -- them held, are nothing (never a left/middle/right press, which
        -- would click things)
        | (cb .&. 0x80) /= 0 = if wheel || drag then MBNone else case base of
            0 -> MBBack
            1 -> MBForward
            _ -> MBNone
        | wheel     = case base of        -- SGR 64..67: up, down, wheel-left, wheel-right
            0 -> MBWheelUp
            1 -> MBWheelDown
            2 -> MBWheelLeft
            _ -> MBWheelRight
        | otherwise = case base of
            0 -> MBLeft
            1 -> MBMiddle
            2 -> MBRight
            _ -> MBNone
      mods = Mods { modShift = (cb .&. 0x04) /= 0
                  , modAlt   = (cb .&. 0x08) /= 0
                  , modCtrl  = (cb .&. 0x10) /= 0 }
  in KMouse MouseEvent
       { meButton  = button
       , meCol     = max 0 (x - 1)
       , meRow     = max 0 (y - 1)
       , mePressed = pressed
       , meDrag    = drag
       , meMods    = mods
       , meClicks  = 1          -- the driver upgrades this to 2/3 for multi-clicks
       , mePx      = Nothing    -- the driver fills this in when it asked for pixels
       }

-- | Largest bracketed-paste payload accepted. Past this the rest of the paste
-- is still drained (so the parser stays in step with the byte stream — losing
-- sync would garble every following keystroke) but discarded, and the editor
-- reports the truncation. Without a cap the payload is whatever the terminal
-- chooses to send, which is a memory bound set by someone else.
maxPasteBytes :: Int
maxPasteBytes = 32 * 1024 * 1024

-- Read a bracketed-paste payload until the ESC [ 201 ~ terminator.
--
-- Scanned in whole chunks with 'BS.breakSubstring' rather than byte by byte: a
-- list-accumulating version cost ~279 bytes of allocation per pasted byte (a
-- 4 MiB paste took 592 ms and 1.1 GB). A terminator can straddle a chunk
-- boundary, so the last five bytes of a terminator-free chunk are carried into
-- the next scan, and whatever follows the terminator in the same read is
-- pushed back for the parser to pick up as ordinary keys.
readPaste :: ByteSource -> IO Key
readPaste src = go mempty 0 False BS.empty
  where
    endMark = BS.pack [0x1b, 0x5b, 0x32, 0x30, 0x31, 0x7e]   -- ESC[201~
    carry = BS.length endMark - 1

    go !acc !n !trunc pending = do
      chunk <- srcChunk src
      if BS.null chunk
        then pure (finish (acc <> byteString pending) (n + BS.length pending) trunc)  -- EOF
        else do
          let buf = if BS.null pending then chunk else pending <> chunk
              (before, rest) = BS.breakSubstring endMark buf
          if BS.null rest
            then do
              -- No terminator yet: emit all but a possible straddling prefix.
              let keep = max 0 (BS.length buf - carry)
                  (emit, pending') = BS.splitAt keep buf
                  (acc', n', trunc') = add acc n trunc emit
              go acc' n' trunc' pending'
            else do
              srcPushBack src (BS.drop (BS.length endMark) rest)
              let (acc', n', trunc') = add acc n trunc before
              pure (finish acc' n' trunc')

    -- Append under the cap; past it the bytes are dropped and the flag set.
    add acc n trunc bs
      | BS.null bs      = (acc, n, trunc)
      | n >= maxPasteBytes = (acc, n, True)
      | room >= BS.length bs = (acc <> byteString bs, n + BS.length bs, trunc)
      | otherwise = (acc <> byteString (BS.take room bs), maxPasteBytes, True)
      where room = maxPasteBytes - n

    finish acc _ trunc =
      let txt = TE.decodeUtf8With TEE.lenientDecode (BL.toStrict (toLazyByteString acc))
      in if trunc then KPasteTruncated txt else KPaste txt

------------------------------------------------------------------------------
-- Parameter helpers

-- Split a parameter string like "1;5" into [1,5]; "?2004" tolerated.
parseParams :: String -> [Int]
parseParams s = map readInt (splitSemi (filter keep s))
  where
    keep c = c == ';' || (c >= '0' && c <= '9')
    readInt "" = 0
    readInt xs = foldl (\a c -> a * 10 + (fromEnum c - fromEnum '0')) 0 xs

splitSemi :: String -> [String]
splitSemi s = case break (== ';') s of
  (a, ';' : rest) -> a : splitSemi rest
  (a, _)          -> [a]

paramAt :: Int -> Int -> [Int] -> Int
paramAt i def ps = case drop (i - 1) ps of
  (x : _) | x /= 0 || i == 1 -> x
  _                          -> def

-- Mods are encoded as 1 + bitmask(shift=1, alt=2, ctrl=4, meta=8).
modsFromParam :: Int -> Mods
modsFromParam p
  | p <= 1    = noMods
  | otherwise =
      let b = p - 1
      in Mods { modShift = (b .&. 1) /= 0
              , modAlt   = (b .&. 2) /= 0
              , modCtrl  = (b .&. 4) /= 0 }

------------------------------------------------------------------------------
-- UTF-8 decoding

-- Decode a character whose UTF-8 lead byte @w@ has been read; pull the
-- continuation bytes from the source.
decodeUtf8Lead :: ByteSource -> Word8 -> IO Char
decodeUtf8Lead src w = do
  let need
        | w >= 0xf0 = 3
        | w >= 0xe0 = 2
        | w >= 0xc0 = 1
        | otherwise = 0
  rest <- readN src need
  pure (decodeOne (w : rest))

readN :: ByteSource -> Int -> IO [Word8]
readN _   0 = pure []
readN src n = do
  mb <- srcNext src
  case mb of
    Nothing -> pure []
    Just b  -> (b :) <$> readN src (n - 1)

decodeOne :: [Word8] -> Char
decodeOne ws =
  let t = decodeUtf8Bytes ws
  in if T.null t then '\xFFFD' else T.head t

decodeUtf8Bytes :: [Word8] -> T.Text
decodeUtf8Bytes = TE.decodeUtf8With TEE.lenientDecode . BS.pack

------------------------------------------------------------------------------
-- SGR-Pixels mouse reports (mode 1016)

-- | What the reader thread knows about SGR-Pixels mouse reports, which
-- image edit mode switches on while its canvas takes the mouse. The driver
-- writes the first three ('App.pixelMouseUpkeep'); the reader updates
-- 'pmLive' itself, from the terminal's own word.
--
-- __Why the reader follows the terminal, not the driver.__ A switch is an
-- escape on its way to the terminal, and reports already in flight (or made
-- before the terminal reads it) still use the old encoding: a cell report
-- read as pixels lands near the top-left corner, a pixel report read as
-- cells lands far off the grid. So the driver sends a DECRQM for 1016 right
-- behind each switch, and the reader changes how it reads reports only when
-- the reply arrives: everything before the reply was made before the switch
-- took effect (the switch and the query travel in one write, so the gap
-- between them is a matter of microseconds). A report that cannot be cells
-- (off the grid) while a switch is pending is read as pixels too.
data PixelMouse = PixelMouse
  { pmCell :: !(Int, Int)  -- ^ One cell in pixels (width, height); (0, 0) unknown.
  , pmGrid :: !(Int, Int)  -- ^ The grid in cells (columns, rows).
  , pmWant :: !Bool        -- ^ The driver has asked for pixel reports.
  , pmLive :: !Bool        -- ^ The terminal's latest DECRPM for 1016 said set.
  } deriving (Eq, Show)

-- | Cell reports, nothing asked for.
pixelMouseOff :: PixelMouse
pixelMouseOff = PixelMouse (0, 0) (0, 0) False False

-- | One parsed key through the reader's pixel-report state: a DECRPM reply
-- for 1016 updates 'pmLive' (and passes on, for the capability fold); a
-- mouse report in pixels becomes the cell it is in, its pixels kept in
-- 'mePx'. Everything else passes through untouched.
pixelMouseStep :: PixelMouse -> Key -> (PixelMouse, Key)
pixelMouseStep pm k = case k of
  KReply (TrDecrqm 1016 st) -> (pm { pmLive = st == 1 || st == 3 }, k)
  KMouse me
    | (cw, ch) <- pmCell pm, cw > 0, ch > 0, pixels me ->
        ( pm
        , KMouse me { meCol = meCol me `div` cw, meRow = meRow me `div` ch
                    , mePx = Just (meCol me, meRow me) } )
  _ -> (pm, k)
  where
    (cols, rows) = pmGrid pm
    pixels me = pmLive pm || (pmWant pm && (meCol me >= cols || meRow me >= rows))
