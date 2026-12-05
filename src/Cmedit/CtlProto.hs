{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The wire format of the terminal panel's control socket (plan 0046 §6.1):
-- how a @cmedit@ started inside the panel asks the outer editor to open a
-- tab.
--
-- A request can only open a path or show text. There is nothing here that
-- could run a command, and nothing may be added that could (plan §9).
--
-- One request per connection, one frame each way (a waiting client then
-- reads a second response frame, 'CtlClosed', when the tab closes):
--
-- > byte 0      0xC1   magic and version
-- > byte 1      type   1 open, 2 text; 0x81 ok, 0x82 closed, 0x83 error
-- > bytes 2..5  payload length, big-endian
-- > payload     fields; a string is a big-endian Word32 length and UTF-8 bytes
-- >   open:  path, has-line byte, line Word32, wait byte
-- >   text:  title, content, wait byte
-- >   error: message
--
-- A reader takes 'ctlHeaderLen' bytes, asks 'ctlFrameLen' how long the whole
-- frame is (refused before any allocation when it is over 'maxCtlFrame'),
-- reads the rest and decodes. Decoding is total: anything malformed,
-- truncated, oversized or not UTF-8 is a 'Left', never an exception.
--
-- A path travels as UTF-8, so a file name that is not valid UTF-8 cannot be
-- opened through the socket.
module Cmedit.CtlProto
  ( CtlReq(..)
  , CtlResp(..)
  , encodeReq
  , decodeReq
  , encodeResp
  , decodeResp
  , maxCtlFrame
    -- * Reading a frame from a stream
  , ctlHeaderLen
  , ctlFrameLen
    -- * Caps
  , maxCtlText
  , maxCtlPath
  , maxCtlTitle
  ) where

import Data.Bits (shiftL, shiftR, (.&.), (.|.))
import qualified Data.ByteString as BS
import Data.ByteString (ByteString)
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Data.Word (Word8)

data CtlReq
  = CtlOpen !FilePath !(Maybe Int) !Bool   -- ^ Absolute path, line, wait until closed.
  | CtlText !Text !Text !Bool              -- ^ Title, content (stdin), wait.
  deriving (Eq, Show)

data CtlResp = CtlOk | CtlClosed | CtlErr !Text
  deriving (Eq, Show)

-- | The largest frame either side accepts: 'maxCtlText' and 8 KiB for the
-- rest.
maxCtlFrame :: Int
maxCtlFrame = maxCtlText + 8 * 1024

-- | Bytes of text content.
maxCtlText :: Int
maxCtlText = 16 * 1024 * 1024

-- | Bytes of a path.
maxCtlPath :: Int
maxCtlPath = 4 * 1024

-- | Bytes of a title or an error message.
maxCtlTitle :: Int
maxCtlTitle = 4 * 1024

-- | Bytes before the payload.
ctlHeaderLen :: Int
ctlHeaderLen = 6

magic :: Word8
magic = 0xC1

-- | From at least the first 'ctlHeaderLen' bytes of a frame: the length of
-- the whole frame, header included.
ctlFrameLen :: ByteString -> Either String Int
ctlFrameLen bs
  | BS.length bs < ctlHeaderLen = Left "control frame: short header"
  | BS.index bs 0 /= magic      = Left "control frame: not a cmedit control frame"
  | total > maxCtlFrame         = Left "control frame: too large"
  | otherwise                   = Right total
  where total = ctlHeaderLen + word32At 2 bs

word32At :: Int -> ByteString -> Int
word32At i bs =
  (fromIntegral (BS.index bs i) `shiftL` 24) .|. (fromIntegral (BS.index bs (i + 1)) `shiftL` 16)
    .|. (fromIntegral (BS.index bs (i + 2)) `shiftL` 8) .|. fromIntegral (BS.index bs (i + 3))

putWord32 :: Int -> ByteString
putWord32 n = BS.pack [ fromIntegral ((n `shiftR` s) .&. 0xff) | s <- [24, 16, 8, 0] ]

putStr32 :: ByteString -> ByteString
putStr32 b = putWord32 (BS.length b) <> b

putBool :: Bool -> ByteString
putBool b = BS.singleton (if b then 1 else 0)

frame :: Word8 -> ByteString -> ByteString
frame ty payload = BS.pack [magic, ty] <> putWord32 (BS.length payload) <> payload

-- | Encode a request. Nothing is cut here: a request over a cap encodes, and
-- the receiver refuses it (compare the length with 'maxCtlFrame' to tell the
-- user first).
encodeReq :: CtlReq -> ByteString
encodeReq (CtlOpen path line wait) =
  frame 1 (putStr32 (TE.encodeUtf8 (T.pack path))
           <> maybe (putBool False <> putWord32 0) (\n -> putBool True <> putWord32 (clampLine n)) line
           <> putBool wait)
encodeReq (CtlText title content wait) =
  frame 2 (putStr32 (TE.encodeUtf8 title) <> putStr32 (TE.encodeUtf8 content) <> putBool wait)

clampLine :: Int -> Int
clampLine = max 0 . min 0x7fffffff

encodeResp :: CtlResp -> ByteString
encodeResp CtlOk        = frame 0x81 BS.empty
encodeResp CtlClosed    = frame 0x82 BS.empty
encodeResp (CtlErr msg) = frame 0x83 (putStr32 (TE.encodeUtf8 msg))

-- The type byte and the payload of a whole frame.
unframe :: ByteString -> Either String (Word8, ByteString)
unframe bs = do
  total <- ctlFrameLen bs
  if BS.length bs /= total
    then Left "control frame: length does not match"
    else Right (BS.index bs 1, BS.drop ctlHeaderLen bs)

-- A parser over what is left of the payload.
type P a = ByteString -> Either String (a, ByteString)

getStr :: String -> Int -> P ByteString
getStr what cap bs
  | BS.length bs < 4       = Left ("control frame: truncated " ++ what)
  | n > cap                = Left ("control frame: " ++ what ++ " too long")
  | BS.length bs - 4 < n   = Left ("control frame: truncated " ++ what)
  | otherwise              = Right (BS.take n (BS.drop 4 bs), BS.drop (4 + n) bs)
  where n = word32At 0 bs

getText :: String -> Int -> P Text
getText what cap bs = do
  (raw, rest) <- getStr what cap bs
  case TE.decodeUtf8' raw of
    Left _  -> Left ("control frame: " ++ what ++ " is not UTF-8")
    Right t -> Right (T.copy t, rest)

getBool :: String -> P Bool
getBool what bs = case BS.uncons bs of
  Just (0, rest) -> Right (False, rest)
  Just (1, rest) -> Right (True, rest)
  Just _         -> Left ("control frame: bad " ++ what)
  Nothing        -> Left ("control frame: truncated " ++ what)

getWord32 :: String -> P Int
getWord32 what bs
  | BS.length bs < 4 = Left ("control frame: truncated " ++ what)
  | otherwise        = Right (word32At 0 bs, BS.drop 4 bs)

done :: a -> ByteString -> Either String a
done x rest
  | BS.null rest = Right x
  | otherwise    = Left "control frame: trailing bytes"

-- | Decode one whole request frame. The path must be absolute, at most
-- 'maxCtlPath' bytes and free of NUL.
decodeReq :: ByteString -> Either String CtlReq
decodeReq bs = do
  (ty, p0) <- unframe bs
  case ty of
    1 -> do
      (path, p1)    <- getText "path" maxCtlPath p0
      (hasLine, p2) <- getBool "line flag" p1
      (line, p3)    <- getWord32 "line" p2
      (wait, p4)    <- getBool "wait flag" p3
      if | T.null path             -> Left "control frame: empty path"
         | T.head path /= '/'      -> Left "control frame: path is not absolute"
         | T.any (== '\NUL') path  -> Left "control frame: NUL in path"
         | line > 0x7fffffff       -> Left "control frame: bad line"
         | not hasLine && line /= 0 -> Left "control frame: bad line"
         | otherwise ->
             done (CtlOpen (T.unpack path) (if hasLine then Just line else Nothing) wait) p4
    2 -> do
      (title, p1)   <- getText "title" maxCtlTitle p0
      (content, p2) <- getText "text" maxCtlText p1
      (wait, p3)    <- getBool "wait flag" p2
      done (CtlText title content wait) p3
    _ -> Left "control frame: unknown request"

-- | Decode one whole response frame.
decodeResp :: ByteString -> Either String CtlResp
decodeResp bs = do
  (ty, p0) <- unframe bs
  case ty of
    0x81 -> done CtlOk p0
    0x82 -> done CtlClosed p0
    0x83 -> do
      (msg, p1) <- getText "message" maxCtlTitle p0
      done (CtlErr msg) p1
    _ -> Left "control frame: unknown response"
