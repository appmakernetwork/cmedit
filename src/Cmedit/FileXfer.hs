{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | kitty's file transfer protocol (OSC 5113, the protocol @kitten transfer@
-- speaks), the pure half: commands and their escape-code encoding, status
-- replies, the paths that cross the tty, the paste of dropped files, and a
-- streamed zlib body for compressed sends. Plan 0051.
--
-- The protocol's words are the /client's/: we are the client (the program
-- in the terminal), the terminal is the other end. A @send@ session sends
-- files to the computer the terminal runs on (our "Download to This
-- Computer"); a @receive@ session receives files from it (our "Upload").
--
-- Everything coming back from the terminal is hostile until checked: a reply
-- is at most 'maxXfcPayload' bytes, every field is validated, and a malformed
-- one is a 'Left', never an exception. Names it hands us are reduced to one
-- checked path component ('safeEntryName') before they touch the disk.
--
-- The IO half (the sessions themselves) is "Cmedit.XferEngine".
module Cmedit.FileXfer
  ( -- * Commands
    Action(..)
  , FType(..)
  , Compress(..)
  , Xfc(..)
  , xfc
  , encodeXfc
  , xfcOsc
  , decodeXfc
  , maxXfcPayload
    -- * Status replies
  , XStatus(..)
  , xfcStatus
    -- * Base64 (standard alphabet; we send it unpadded, as kitty does)
  , b64Encode
  , b64Decode
    -- * Paths
  , remoteBaseName
  , safeEntryName
  , remoteDest
  , joinRemote
  , parsePathList
  , parsePastePaths
  , percentDecode
  , maxDropPaths
    -- * Streamed zlib
  , ZStream
  , zStart
  , zFeed
  , zFinish
  , zPieceSize
    -- * Hub state
  , XferUi(..)
  , xferUi0
  ) where

import Data.Bits ((.&.), (.|.), shiftL, shiftR)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import Data.Char (chr, isDigit, isSpace, ord, isAsciiLower, isAsciiUpper, digitToInt, isHexDigit)
import Data.List (dropWhileEnd, isPrefixOf)
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TEE
import Data.Word (Word8, Word32)
import Foreign.Ptr (Ptr)
import Foreign.Storable (pokeByteOff)
import System.IO.Unsafe (unsafeDupablePerformIO)

import Cmedit.Deflate (adler32Update, deflateSyncPiece)
import Cmedit.Gfx (base64Strict)

------------------------------------------------------------------------------
-- Commands

data Action = AcSend | AcFile | AcData | AcEndData | AcReceive | AcCancel | AcStatus | AcFinish
  deriving (Eq, Show)

data FType = FtRegular | FtDirectory | FtSymlink | FtLink
  deriving (Eq, Show)

data Compress = ZNone | ZZlib
  deriving (Eq, Show)

-- | One transfer command, either direction. Field defaults are the
-- protocol's: an integer of -1 is "unspecified", a string or data field
-- that is empty is not sent.
data Xfc = Xfc
  { xAc     :: !Action
  , xZip    :: !Compress
  , xFt     :: !FType
  , xRsync  :: !Bool          -- ^ @tt=rsync@ (we never ask for it; parsed so a reply carrying it decodes)
  , xId     :: !String        -- ^ session id (safe string)
  , xFid    :: !String        -- ^ file id (safe string)
  , xQuiet  :: !Int
  , xMtime  :: !Int           -- ^ nanoseconds since the epoch, -1 unspecified
  , xPerm   :: !Int           -- ^ UNIX permission bits, -1 unspecified
  , xSize   :: !Int           -- ^ bytes, -1 unspecified
  , xName   :: !String        -- ^ a path (UTF-8, base64 on the wire)
  , xStatus :: !String        -- ^ a status (UTF-8, base64 on the wire)
  , xParent :: !String        -- ^ parent's file id (safe string)
  , xData   :: !BS.ByteString -- ^ binary data (base64 on the wire)
  } deriving (Eq, Show)

-- | A command with every other field at its default.
xfc :: Action -> String -> Xfc
xfc ac sid = Xfc ac ZNone FtRegular False sid "" 0 (-1) (-1) (-1) "" "" "" BS.empty

-- | The longest reply payload we accept (after @5113;@). A data reply is at
-- most 4096 bytes before base64 (~5.5 KB), a file listing at most a 4096-byte
-- path and a link target: 64 KiB is generous and still bounded.
maxXfcPayload :: Int
maxXfcPayload = 65536

-- | The command's payload: @key=value;key=value@, in a fixed key order,
-- default-valued keys left out.
encodeXfc :: Xfc -> BS.ByteString
encodeXfc c = BS.intercalate ";" [ k <> "=" <> v | (k, v) <- fields ]
  where
    fields =
      [ ("ac", actionName (xAc c)) ]
      ++ [ ("zip", "zlib") | xZip c == ZZlib ]
      ++ [ ("ft", ftName (xFt c)) | xFt c /= FtRegular ]
      ++ [ ("tt", "rsync") | xRsync c ]
      ++ [ ("id", safe (xId c)) | not (null (xId c)) ]
      ++ [ ("fid", safe (xFid c)) | not (null (xFid c)) ]
      ++ [ ("q", int (xQuiet c)) | xQuiet c /= 0 ]
      ++ [ ("mod", int (xMtime c)) | xMtime c /= -1 ]
      ++ [ ("prm", int (xPerm c)) | xPerm c /= -1 ]
      ++ [ ("sz", int (xSize c)) | xSize c /= -1 ]
      ++ [ ("n", b64Encode (utf8 (xName c))) | not (null (xName c)) ]
      ++ [ ("st", b64Encode (utf8 (xStatus c))) | not (null (xStatus c)) ]
      ++ [ ("pr", safe (xParent c)) | not (null (xParent c)) ]
      ++ [ ("d", b64Encode (xData c)) | not (BS.null (xData c)) ]
    int = BC.pack . show
    safe = BC.pack . filter isSafeChar

-- | The whole escape sequence: @OSC 5113 ; payload ST@.
xfcOsc :: Xfc -> BS.ByteString
xfcOsc c = BS.concat ["\x1b]5113;", encodeXfc c, "\x1b\\"]

actionName :: Action -> BS.ByteString
actionName a = case a of
  AcSend -> "send"; AcFile -> "file"; AcData -> "data"; AcEndData -> "end_data"
  AcReceive -> "receive"; AcCancel -> "cancel"; AcStatus -> "status"; AcFinish -> "finish"

ftName :: FType -> BS.ByteString
ftName t = case t of
  FtRegular -> "regular"; FtDirectory -> "directory"; FtSymlink -> "symlink"; FtLink -> "link"

-- | The characters of the protocol's @safe_string@: @[0-9a-zA-Z_:./\@-]@.
isSafeChar :: Char -> Bool
isSafeChar ch = isAsciiLower ch || isAsciiUpper ch || isDigit ch || ch `elem` ("_:./@-" :: String)

utf8 :: String -> BS.ByteString
utf8 = TE.encodeUtf8 . T.pack

-- | Decode a payload (what follows @5113;@). Unknown keys are ignored, as the
-- spec asks; a known key with a bad value, a missing action or an oversized
-- payload is an error.
decodeXfc :: BS.ByteString -> Either String Xfc
decodeXfc p
  | BS.length p > maxXfcPayload = Left "file transfer reply too long"
  | otherwise = do
      c <- foldl step (Right (xfc AcStatus "")) (BS.split 0x3b p)
      if hasAction then Right c else Left "file transfer reply without an action"
  where
    hasAction = any (\f -> BS.takeWhile (/= 0x3d) f == "ac") (BS.split 0x3b p)
    step acc f = acc >>= \c ->
      let (k, rest) = BS.break (== 0x3d) f
          v = BS.drop 1 rest
      in if BS.null rest || BS.null k || not (BC.all isKeyChar k) then Right c
         else field c k v
    isKeyChar ch = isAsciiLower ch || isAsciiUpper ch || isDigit ch || ch == '_'
    field c k v = case k of
      "ac"  -> (\a -> c { xAc = a }) <$> enumOf "action" actions v
      "zip" -> (\z -> c { xZip = z }) <$> enumOf "compression" [("none", ZNone), ("zlib", ZZlib)] v
      "ft"  -> (\t -> c { xFt = t }) <$> enumOf "file type"
                 [("regular", FtRegular), ("directory", FtDirectory), ("symlink", FtSymlink), ("link", FtLink)] v
      "tt"  -> (\t -> c { xRsync = t }) <$> enumOf "transmission type" [("simple", False), ("rsync", True)] v
      "id"  -> (\s -> c { xId = s }) <$> safeStr v
      "fid" -> (\s -> c { xFid = s }) <$> safeStr v
      "pr"  -> (\s -> c { xParent = s }) <$> safeStr v
      "q"   -> (\n -> c { xQuiet = n }) <$> intOf v
      "mod" -> (\n -> c { xMtime = n }) <$> intOf v
      "prm" -> (\n -> c { xPerm = n }) <$> intOf v
      "sz"  -> (\n -> c { xSize = n }) <$> intOf v
      "n"   -> (\s -> c { xName = s }) <$> textOf v
      "st"  -> (\s -> c { xStatus = s }) <$> textOf v
      "d"   -> (\d -> c { xData = d }) <$> maybe (Left "bad base64 in data") Right (b64Decode v)
      "pw"  -> Right c   -- the bypass hash: only ever sent by clients
      _     -> Right c
    actions = [ ("send", AcSend), ("file", AcFile), ("data", AcData), ("end_data", AcEndData)
              , ("receive", AcReceive), ("cancel", AcCancel), ("status", AcStatus), ("finish", AcFinish) ]
    enumOf what tbl v = maybe (Left ("bad " ++ what)) Right (lookup v tbl)
    safeStr v
      | BS.length v > 256 = Left "identifier too long"
      | otherwise = Right (filter isSafeChar (BC.unpack v))
    -- mtimes are nanoseconds since the epoch: 19 digits, so read as an
    -- Integer and refuse anything past Int's range rather than wrap
    intOf v = case BC.unpack v of
      ('-' : ds) | okDigits ds -> inRange (negate (read ds))
      ds | okDigits ds -> inRange (read ds)
      _ -> Left "bad integer"
    okDigits ds = not (null ds) && length ds <= 19 && all isDigit ds
    inRange :: Integer -> Either String Int
    inRange n
      | n > toInteger (maxBound :: Int) || n < negate (toInteger (maxBound :: Int)) = Left "bad integer"
      | otherwise = Right (fromInteger n)
    textOf v = case b64Decode v of
      Nothing -> Left "bad base64 in a string field"
      Just b | BS.length b > 8192 -> Left "string field too long"
             | otherwise -> case TE.decodeUtf8' b of
                 Left _ -> Left "string field is not UTF-8"
                 Right t -> Right (T.unpack t)

------------------------------------------------------------------------------
-- Status

-- | A @status@ reply's value. kitty sends @CODE@ or @CODE:message@; the codes
-- that are not errors have names of their own.
data XStatus = StOk | StStarted | StProgress | StCanceled | StErr !String !String
  deriving (Eq, Show)

xfcStatus :: String -> XStatus
xfcStatus s = case s of
  "OK"       -> StOk
  "STARTED"  -> StStarted
  "PROGRESS" -> StProgress
  "CANCELED" -> StCanceled
  _ -> let (code, rest) = break (== ':') s
       in if all (\ch -> isAsciiUpper ch || isDigit ch || ch == '_') code && not (null code) && length code <= 16
            then StErr code (dropWhile isSpace (drop 1 rest))
            else StErr "" s

------------------------------------------------------------------------------
-- Base64

-- | Standard base64 without padding (kitty's own encoder leaves it off).
b64Encode :: BS.ByteString -> BS.ByteString
b64Encode = BS.dropWhileEnd (== 0x3d) . base64Strict

-- | Standard base64, padded or not; Nothing on any other byte or a dangling
-- bit group. Four characters to three bytes at a time through a table: it
-- is the hot loop of an upload (every data reply is ~5.5 KB of it), and the
-- bit-at-a-time version held the session to about 57 MB/s of payload.
b64Decode :: BS.ByteString -> Maybe BS.ByteString
b64Decode src0
  | n `rem` 4 == 1 = Nothing
  | otherwise =
      let (out, ok) = unsafeDupablePerformIO (BI.createUptoN' outLen (\ptr -> go ptr 0 0))
      in if ok then Just out else Nothing
  where
    src = BS.dropWhileEnd (== 0x3d) src0
    n = BS.length src
    outLen = n * 3 `quot` 4
    -- 0..63, or 0xff for a byte outside the alphabet
    t :: Int -> Int
    t i = fromIntegral (BU.unsafeIndex b64Table (fromIntegral (BU.unsafeIndex src i)))
    go :: Ptr Word8 -> Int -> Int -> IO (Int, Bool)
    go !ptr !i !o
      | n - i >= 4 = do
          let a = t i; b = t (i + 1); c = t (i + 2); d = t (i + 3)
          if (a .|. b .|. c .|. d) .&. 0x80 /= 0 then pure (o, False) else do
            let w = (a `shiftL` 18) .|. (b `shiftL` 12) .|. (c `shiftL` 6) .|. d
            pokeByteOff ptr o (fromIntegral (w `shiftR` 16) :: Word8)
            pokeByteOff ptr (o + 1) (fromIntegral (w `shiftR` 8) :: Word8)
            pokeByteOff ptr (o + 2) (fromIntegral w :: Word8)
            go ptr (i + 4) (o + 3)
      | n - i == 3 = do
          let a = t i; b = t (i + 1); c = t (i + 2)
          if (a .|. b .|. c) .&. 0x80 /= 0 then pure (o, False) else do
            let w = (a `shiftL` 18) .|. (b `shiftL` 12) .|. (c `shiftL` 6)
            pokeByteOff ptr o (fromIntegral (w `shiftR` 16) :: Word8)
            pokeByteOff ptr (o + 1) (fromIntegral (w `shiftR` 8) :: Word8)
            pure (o + 2, True)
      | n - i == 2 = do
          let a = t i; b = t (i + 1)
          if (a .|. b) .&. 0x80 /= 0 then pure (o, False) else do
            pokeByteOff ptr o (fromIntegral (((a `shiftL` 18) .|. (b `shiftL` 12)) `shiftR` 16) :: Word8)
            pure (o + 1, True)
      | otherwise = pure (o, True)

-- | The decoding table: each byte's six bits, 0xff outside the alphabet.
b64Table :: BS.ByteString
b64Table = BS.pack [ val ch | ch <- [0 .. 255] ]
  where
    val :: Word8 -> Word8
    val ch
      | ch >= 0x41 && ch <= 0x5a = ch - 0x41
      | ch >= 0x61 && ch <= 0x7a = ch - 0x47
      | ch >= 0x30 && ch <= 0x39 = ch + 4
      | ch == 0x2b = 62
      | ch == 0x2f = 63
      | otherwise = 0xff
{-# NOINLINE b64Table #-}

------------------------------------------------------------------------------
-- Paths

-- | The last component of a terminal-side (POSIX) path.
remoteBaseName :: String -> String
remoteBaseName p = case dropWhileEnd (== '/') p of
  "" -> ""
  q  -> reverse (takeWhile (/= '/') (reverse q))

-- | A name the terminal gave us, as one path component we will create here,
-- or Nothing: empty, @.@ or @..@, a separator of either kind, NUL or another
-- control character, or longer than 255 UTF-8 bytes. Only names that pass are
-- ever joined to a destination, so nothing from the terminal can reach outside
-- the folder it is going into.
safeEntryName :: String -> Maybe String
safeEntryName s
  | null s || s == "." || s == ".." = Nothing
  | any bad s = Nothing
  | BS.length (utf8 s) > 255 = Nothing
  | otherwise = Just s
  where bad ch = ch == '/' || ch == '\\' || ord ch < 0x20 || ch == '\x7f'

-- | A destination folder on the terminal's computer, as typed: absolute or
-- relative to its home (@~@, @~/x@; a bare relative path is taken from home,
-- as the protocol does). Trailing separators go.
remoteDest :: String -> Either String String
remoteDest s0
  | null s = Left "Type a folder on this computer, such as ~/Downloads"
  | any (\ch -> ord ch < 0x20) s = Left "That folder name has control characters in it"
  | s == "~" || s == "/" = Right s
  | "~/" `isPrefixOf` s || "/" `isPrefixOf` s = Right (trimEnd s)
  | otherwise = Right ("~/" ++ trimEnd s)
  where
    s = dropWhileEnd isSpace (dropWhile isSpace s0)
    trimEnd q = case dropWhileEnd (== '/') q of { "" -> "/"; r -> r }

-- | @dir/name@ for terminal-side paths.
joinRemote :: String -> String -> String
joinRemote d n
  | "/" `isSuffixOf'` d = d ++ n
  | otherwise = d ++ "/" ++ n
  where isSuffixOf' a b = reverse a `isPrefixOf` reverse b

-- | Split a list of paths the way a shell would: whitespace between them,
-- single quotes literal, double quotes with backslash escapes, a backslash
-- escaping the next character. @file://@ URIs become paths (percent-decoded,
-- the host dropped). An unterminated quote is an error.
parsePathList :: Text -> Either String [String]
parsePathList t = map fromUri <$> go (T.unpack t)
  where
    go s = case dropWhile isSpace s of
      "" -> Right []
      s' -> do (w, rest) <- word "" s'
               (w :) <$> go rest
    word acc s = case s of
      [] -> Right (reverse acc, [])
      (ch : rest)
        | isSpace ch -> Right (reverse acc, rest)
        | ch == '\'' -> case break (== '\'') rest of
            (lit, _ : rest') -> word (reverse lit ++ acc) rest'
            _ -> Left "A quote is not closed"
        | ch == '"' -> dq acc rest
        | ch == '\\' -> case rest of
            ('\n' : rest') -> word acc rest'
            (c2 : rest') -> word (c2 : acc) rest'
            [] -> Right (reverse acc, [])
        | otherwise -> word (ch : acc) rest
    dq acc s = case s of
      [] -> Left "A quote is not closed"
      ('"' : rest) -> word acc rest
      ('\\' : c2 : rest) | c2 `elem` ("\"\\$`" :: String) -> dq (c2 : acc) rest
      (ch : rest) -> dq (ch : acc) rest
    fromUri w
      | "file://" `isPrefixOf` w =
          let afterScheme = drop 7 w
              path = dropWhile (/= '/') afterScheme
          in percentDecode path
      | otherwise = w

-- | Decode @%XX@ escapes (the bytes are UTF-8); a @%@ not followed by two hex
-- digits stays as it is.
percentDecode :: String -> String
percentDecode s = T.unpack (TE.decodeUtf8With TEE.lenientDecode (BS.pack (go (BS.unpack (utf8 s)))))
  where
    go (0x25 : a : b : rest)
      | isHexDigit (w2c a), isHexDigit (w2c b) =
          fromIntegral (digitToInt (w2c a) * 16 + digitToInt (w2c b)) : go rest
    go (x : rest) = x : go rest
    go [] = []
    w2c = chr . fromIntegral

-- | At most this many paths in one dropped paste.
maxDropPaths :: Int
maxDropPaths = 100

-- | A paste that is nothing but absolute paths (what dropping files on a
-- terminal types: quoted, escaped, or as @file://@ URIs; one or several),
-- or Nothing. Pastes over 64 KiB, with more than 'maxDropPaths' paths or with
-- control characters other than line breaks are never paths. Several lines
-- are read first as one raw path each (kitty's way: a name's quotes and
-- spaces are its own); otherwise the paste is split the shell way, and if
-- that leaves something not absolute, each line is tried as one path (a
-- terminal that pastes a single unquoted path with spaces).
parsePastePaths :: Text -> Maybe [String]
parsePastePaths t
  | T.length t > 65536 = Nothing
  | T.any (\ch -> ord ch < 0x20 && ch /= '\n' && ch /= '\r' && ch /= '\t') t = Nothing
  -- several lines: one raw path per line first (kitty pastes dropped files
  -- that way, so quotes and spaces in a name are the name's own)
  | multiLine, ok lineWise = Just lineWise
  | Right ps <- parsePathList t, ok ps = Just ps
  | ok lineWise = Just lineWise
  | otherwise = Nothing
  where
    multiLine = length (filter (not . T.null . T.strip) (T.lines (T.replace "\r" "\n" t))) > 1
    ok ps = not (null ps) && length ps <= maxDropPaths && all absolute ps
    absolute p = "/" `isPrefixOf` p && p /= "/"
    lineWise = [ fromLine l | l <- map (T.unpack . T.strip) (T.lines (T.replace "\r" "\n" t)), not (null l) ]
    fromLine l
      | "file://" `isPrefixOf` l = percentDecode (dropWhile (/= '/') (drop 7 l))
      | otherwise = l

------------------------------------------------------------------------------
-- Streamed zlib (RFC 1950) for sends

-- | A zlib stream being written piece by piece: whether the two header bytes
-- have gone out, and the Adler-32 of everything fed so far.
data ZStream = ZStream !Bool !Word32

zStart :: ZStream
zStart = ZStream False 1

-- | How much input one piece takes: every piece ends byte-aligned (a sync
-- flush), and an incompressible one goes out as a single stored block.
zPieceSize :: Int
zPieceSize = 32768

-- | The next bytes of the stream for a piece of input (at most 65535 bytes).
-- Each piece is one non-final DEFLATE block ending in a sync flush, or a
-- stored block when compressing would not make it smaller.
zFeed :: ZStream -> BS.ByteString -> (ZStream, BS.ByteString)
zFeed (ZStream started ad) piece
  | BS.null piece = (ZStream started ad, BS.empty)
  | otherwise =
      let comp = deflateSyncPiece piece
          n = BS.length piece
          stored = BS.pack [0x00, fromIntegral n, fromIntegral (n `shiftR` 8)
                           , fromIntegral (complement16 n), fromIntegral (complement16 n `shiftR` 8)] <> piece
          body = if BS.length comp < BS.length stored then comp else stored
      in (ZStream True (adler32Update ad piece), (if started then BS.empty else zHeader) <> body)
  where complement16 x = 0xFFFF - x

-- | The end of the stream: an empty final stored block and the Adler-32.
zFinish :: ZStream -> BS.ByteString
zFinish (ZStream started ad) =
  (if started then BS.empty else zHeader)
  <> BS.pack [0x01, 0x00, 0x00, 0xFF, 0xFF]
  <> BS.pack [ fromIntegral (ad `shiftR` 24), fromIntegral (ad `shiftR` 16)
             , fromIntegral (ad `shiftR` 8), fromIntegral ad ]

zHeader :: BS.ByteString
zHeader = BS.pack [0x78, 0x01]

------------------------------------------------------------------------------
-- Hub state

-- | The hub's view of file transfers (global, not per document).
data XferUi = XferUi
  { xuOK      :: !Bool        -- ^ The terminal is a kitty that speaks the protocol (the driver mirrors 'Cmedit.Caps.supportsFileTransfer').
  , xuBusy    :: !Bool        -- ^ A transfer is running (one at a time); Esc cancels it.
  , xuDest    :: !Text        -- ^ The last download destination typed this session.
  , xuTargets :: ![FilePath]  -- ^ What the open Download dialog will send.
  , xuInto    :: !FilePath    -- ^ Where the open Upload or drop dialog will receive.
  , xuDrop    :: ![String]    -- ^ The dropped paths the open drop dialog offers to upload.
  , xuCancelling :: !Bool     -- ^ Cancel was asked for and the session has not ended yet: Esc is Esc again.
  , xuUpload  :: !Bool        -- ^ The running transfer is an upload: a stop lands only after the file
                              --   arriving now (kitty queues its data ahead of keys), so the hint says so.
  } deriving (Eq, Show)

xferUi0 :: XferUi
xferUi0 = XferUi False False "~/Downloads/" [] "" [] False False
