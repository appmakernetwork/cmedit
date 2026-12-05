{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Both ends of the terminal panel's control socket (plan 0046 §6.1) as
-- IO over a 'Handle': reading one frame, and the client that a @cmedit@
-- started inside the panel runs instead of a nested editor.
--
-- The wire format is "Cmedit.CtlProto"'s. The socket calls are
-- "Cmedit.Term"'s ('ctlConnect' is a 'Left' on Windows, where the client
-- therefore always falls back to running the editor).
--
-- __The client.__ @cmedit [--wait] [+N] file[:line[:col]] ... [-]@ with
-- @CMEDIT_SOCKET@ set: one connection and one request per file (an
-- absolute path; @path:line@ is read as a line only when @path:line@ is not
-- itself an existing file), @-@ sends standard input (at most
-- 'maxCtlText' bytes, the rest dropped with a note) as a new document.
-- Without @--wait@ it exits once every request is acknowledged; with it,
-- it waits for every tab to close ('CtlClosed') and exits 0, or 1 when the
-- editor refused a request or went away. When the first connection fails
-- (no editor there any more) it returns 'Nothing' and the caller runs the
-- editor as usual.
module Cmedit.CtlClient
  ( readCtlFrame
  , writeCtl
  , runClient
  , readStdinBounded
  ) where

import Control.Exception (IOException, SomeException, try)
import Control.Monad (forM)
import Data.Maybe (isJust)
import qualified Data.ByteString as BS
import Data.ByteString (ByteString)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TEE
import System.Directory (doesFileExist, doesDirectoryExist, makeAbsolute)
import System.IO

import Cmedit.CtlProto
import Cmedit.Term (ctlConnect)
import Cmedit.TermCouple (ClientArgs(..), ClientItem(..), splitLineSuffix)

-- | One frame from a stream: 'Nothing' at a clean end of stream before any
-- byte (a probe that connected and left), 'Left' for a short, oversized or
-- broken frame. A header over 'maxCtlFrame' is refused before anything else
-- is read, and the rest is read in chunks of at most 'ctlChunk' bytes, so
-- what it holds is what has arrived, never what the header claims: a peer
-- that announces 16 MiB and stalls costs a chunk, not 16 MiB.
readCtlFrame :: Handle -> IO (Maybe (Either String ByteString))
readCtlFrame h = do
  -- only I/O errors are answers: a timeout or a kill around the read
  -- must reach its caller
  r <- try (BS.hGet h ctlHeaderLen) :: IO (Either IOException ByteString)
  case r of
    Left e -> pure (Just (Left (show e)))
    Right hdr
      | BS.null hdr -> pure Nothing
      | BS.length hdr < ctlHeaderLen -> pure (Just (Left "truncated frame"))
      | otherwise -> case ctlFrameLen hdr of
          Left e -> pure (Just (Left e))
          Right n -> do
            r2 <- try (readBody (n - ctlHeaderLen) []) :: IO (Either IOException (Maybe [ByteString]))
            pure $ Just $ case r2 of
              Left e -> Left (show e)
              Right Nothing -> Left "truncated frame"
              Right (Just cs) -> Right (BS.concat (hdr : reverse cs))
  where
    readBody 0 acc = pure (Just acc)
    readBody left acc = do
      c <- BS.hGetSome h (min ctlChunk left)
      if BS.null c then pure Nothing else readBody (left - BS.length c) (c : acc)

-- | The most a frame read takes from the stream at once.
ctlChunk :: Int
ctlChunk = 64 * 1024

-- | Write bytes and flush; 'False' when the other end has gone.
writeCtl :: Handle -> ByteString -> IO Bool
writeCtl h bs = do
  r <- try (BS.hPut h bs >> hFlush h) :: IO (Either SomeException ())
  pure (either (const False) (const True) r)

-- | Read standard input up to @cap@ bytes: the bytes, and whether more
-- was there (and dropped).
readStdinBounded :: Int -> IO (ByteString, Bool)
readStdinBounded cap = do
  hSetBinaryMode stdin True
  go 0 []
  where
    go n acc
      | n > cap = let all' = BS.concat (reverse acc) in pure (BS.take cap all', True)
      | otherwise = do
          c <- BS.hGetSome stdin 65536
          if BS.null c then pure (BS.concat (reverse acc), False) else go (n + BS.length c) (c : acc)

-- | Run the client against the socket at @sock@. 'Nothing': the editor is
-- not there (fall back to running one); 'Just' the exit status.
runClient :: FilePath -> ClientArgs -> IO (Maybe Int)
runClient sock ca = do
  reqs <- forM (caItems ca) toReq
  go True reqs []
  where
    toReq item = case item of
      CIStdin -> do
        (bs, cut) <- readStdinBounded maxCtlText
        let txt = TE.decodeUtf8With TEE.lenientDecode bs
        if cut then hPutStrLn stderr ("cmedit: standard input is over "
                      ++ show (maxCtlText `div` (1024 * 1024)) ++ " MiB; the editor shows the first "
                      ++ show (maxCtlText `div` (1024 * 1024)) ++ " MiB")
               else pure ()
        pure (Right (CtlText T.empty txt (caWait ca)))
      CIFile p ml -> do
        whole <- doesFileExist p
        dir <- doesDirectoryExist p
        (q, l) <- case splitLineSuffix p of
          Just (q, l, _) | not whole, not dir -> do
            e <- doesFileExist q
            pure (if e then (q, Just l) else (p, ml))
          _ -> pure (p, ml)
        isDir <- doesDirectoryExist q
        if isDir then pure (Left (q ++ " is a directory")) else do
          a <- makeAbsolute q
          pure (Right (CtlOpen a l (caWait ca)))
    -- send each request on its own connection; the first failure to
    -- connect means there is no editor
    go _ [] sent = finish (reverse sent)
    go first (Left msg : rest) sent = do
      hPutStrLn stderr ("cmedit: " ++ msg)
      go first rest (Nothing : sent)
    go first (Right req : rest) sent = do
      c <- ctlConnect sock
      case c of
        Left _ | first -> pure Nothing
        Left e -> hPutStrLn stderr ("cmedit: " ++ e) >> go False rest (Nothing : sent)
        Right h -> do
          let bytes = encodeReq req
          if BS.length bytes > maxCtlFrame
            then hPutStrLn stderr "cmedit: the request is too large" >> hClose h >> go False rest (Nothing : sent)
            else do
              ok <- writeCtl h bytes
              resp <- if ok then readResp h else pure Nothing
              case resp of
                Nothing | first -> hClose h >> pure Nothing
                Nothing -> hPutStrLn stderr "cmedit: the editor did not answer" >> hClose h >> go False rest (Nothing : sent)
                Just CtlOk -> go False rest (Just h : sent)
                Just (CtlErr m) -> do
                  hPutStrLn stderr ("cmedit: " ++ T.unpack m)
                  hClose h
                  go False rest (Nothing : sent)
                Just CtlClosed -> hClose h >> go False rest (Just h : sent)
    finish hs
      | caWait ca = do
          oks <- forM hs $ \mh -> case mh of
            Nothing -> pure False
            Just h -> do
              r <- readResp h
              hClose h
              case r of
                Just CtlClosed -> pure True
                Just (CtlErr m) -> hPutStrLn stderr ("cmedit: " ++ T.unpack m) >> pure False
                _ -> hPutStrLn stderr "cmedit: the editor went away" >> pure False
          pure (Just (if and oks then 0 else 1))
      | otherwise = do
          mapM_ (maybe (pure ()) hClose) hs
          pure (Just (if all isJust hs then 0 else 1))
    readResp h = do
      f <- readCtlFrame h
      pure $ case f of
        Just (Right bs) -> either (const Nothing) Just (decodeResp bs)
        _ -> Nothing
