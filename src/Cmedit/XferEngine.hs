{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | kitty file transfer sessions (OSC 5113, plan 0051), the IO half: a
-- download ("send" in the protocol's words) of files and folders from here
-- to the computer the terminal runs on, and an upload ("receive") of paths
-- on that computer into a folder here. "Cmedit.FileXfer" holds the codec.
--
-- A session runs as one background job ("Cmedit.Jobs") talking through an
-- 'XferIO': commands go out through the event loop, which writes them
-- between frames (so nothing interleaves with a frame's bytes), and replies
-- come in from the input reader thread, which hands every OSC 5113 payload
-- straight to the running session ('routeXferReply') and drops them when
-- none runs. The tests drive the same functions against a terminal played
-- in Haskell.
--
-- Bounded throughout: a file is read and sent a piece at a time with at
-- most 'sendWindow' bytes unacknowledged, received data goes to disk as it
-- arrives (compressed files are only requested up to 'maxZipUpload'),
-- listings stop at 'maxXferEntries', and a terminal that stops answering is
-- given up on after 'replyTimeoutMs'.
--
-- What lands here is never written under its real name until it is
-- complete: data goes to a hidden temporary beside the destination and is
-- renamed into place at the end, and a cancelled or failed file leaves
-- nothing behind. Names never overwrite: a clash gets the next free
-- 'duplicateName' (@name-copy.ext@, @name-copy2.ext@, ...), here by looking,
-- on the terminal's side by asking it first ('probeNames'). Everything the
-- terminal names is reduced to one checked component ('safeEntryName').
module Cmedit.XferEngine
  ( -- * Driver state
    XferDrv(..)
  , newXferDrv
  , XferMsg(..)
  , routeXferReply
  , xferIOFor
  , newSessionId
    -- * Sessions
  , XferIO(..)
  , XEvent(..)
  , DownloadReq(..)
  , UploadReq(..)
  , XferResult(..)
  , runDownload
  , runUpload
    -- * Limits
  , maxXferEntries
  , sendWindow
  , maxZipUpload
  , replyTimeoutMs
  ) where

import Control.Concurrent.STM
import Control.Exception (SomeException, IOException, catch, finally, fromException, mask, onException, throwIO, toException, try, SomeAsyncException)
import Control.Monad (foldM, forM, forM_, unless, when)
import qualified Data.ByteString as BS
import Data.Char (isSpace, ord)
import Data.IORef
import Data.List (sortOn)
import qualified Data.Map.Strict as M
import Data.Maybe (fromMaybe, isNothing, mapMaybe)
import qualified Data.Set as S
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Data.Time.Clock (UTCTime)
import Data.Time.Clock.POSIX (posixSecondsToUTCTime, utcTimeToPOSIXSeconds)
import Data.Word (Word32)
import GHC.Clock (getMonotonicTime, getMonotonicTimeNSec)
import System.Directory
import System.FilePath ((</>), takeDirectory, takeFileName, dropTrailingPathSeparator)
import System.IO

import Cmedit.Deflate (adler32)
import Cmedit.EditorState (duplicateName, humanSize)
import Cmedit.FileXfer
import Cmedit.Inflate (inflateDyn)
import Cmedit.Term (EntryStat(..), statEntry, pathStat, RawFile, rawOpenRead, rawCreateNew, rawRead, rawWrite, rawClose, removeFileSafe, renameNoReplaceSafe)
import Cmedit.FileCopy (tempName)
import System.IO.Error (isAlreadyExistsError)
import Cmedit.TermTypes (PathStat(..))

------------------------------------------------------------------------------
-- Driver state

-- | The driver's half of transfers. One session at a time.
data XferDrv = XferDrv
  { xdIn     :: !(TBQueue BS.ByteString) -- ^ Reply payloads, from the reader thread.
  , xdLive   :: !(TVar Bool)             -- ^ A session runs: only then are replies queued.
  , xdCancel :: !(TVar Bool)             -- ^ Esc (or quitting) asked the session to cancel.
  , xdOut    :: !(TQueue XferMsg)        -- ^ To the event loop.
  , xdSeq    :: !(IORef Int)             -- ^ Session counter, for ids.
  , xdGen    :: !(TVar Int)              -- ^ The current session's generation: messages of an older one are stale.
  }

-- | What a session tells the event loop.
data XferMsg
  = XmOut !BS.ByteString   -- ^ Bytes for the tty (whole escape sequences).
  | XmStatus !Int !Text    -- ^ Progress for the status bar (the session's generation).
  | XmDone !Int !XferResult -- ^ The session ended (its generation: a stale end is dropped).

newXferDrv :: IO XferDrv
newXferDrv = XferDrv <$> newTBQueueIO 64 <*> newTVarIO False <*> newTVarIO False
                     <*> newTQueueIO <*> newIORef 0 <*> newTVarIO 0

-- | The reader thread's hook for an OSC 5113 payload: queued for the running
-- session, dropped when there is none (a late reply after a cancel, or a
-- terminal talking out of turn). Blocks while the session's queue is full,
-- which stops the reader and so the terminal: back-pressure for uploads. The
-- block ends the moment the session ends ('xdLive' is re-read).
routeXferReply :: XferDrv -> BS.ByteString -> IO ()
routeXferReply xd p = atomically $ do
  live <- readTVar (xdLive xd)
  when live (writeTBQueue (xdIn xd) p)

-- | A fresh session id: unique enough across sessions and processes.
newSessionId :: XferDrv -> IO String
newSessionId xd = do
  n <- atomicModifyIORef' (xdSeq xd) (\k -> (k + 1, k + 1))
  t <- getMonotonicTimeNSec
  pure ("cmedit-" ++ show (t `mod` 1000000000000) ++ "-" ++ show n)

-- | The 'XferIO' a driver job of generation @gen@ uses.
xferIOFor :: XferDrv -> Int -> XferIO
xferIOFor xd gen = XferIO
  { xioSend = \cs -> atomically (writeTQueue (xdOut xd) (XmOut (BS.concat (map xfcOsc cs))))
  , xioRecv = \watch ms -> do
      tv <- registerDelay (ms * 1000)
      ev <- atomically $
              (do c <- readTVar (xdCancel xd); check (watch && c); writeTVar (xdCancel xd) False; pure Nothing)
              `orElse` (Just . Just <$> readTBQueue (xdIn xd))
              `orElse` (readTVar tv >>= check >> pure (Just Nothing))
      pure $ case ev of
        Nothing -> Just XCancel
        Just Nothing -> Nothing
        Just (Just p) -> Just (either XBad XReply (decodeXfc p))
  , xioStatus = \t -> atomically (writeTQueue (xdOut xd) (XmStatus gen t))
  }

------------------------------------------------------------------------------
-- Sessions

-- | How a session talks to the terminal.
data XferIO = XferIO
  { xioSend   :: [Xfc] -> IO ()                 -- ^ Commands, in order.
  , xioRecv   :: Bool -> Int -> IO (Maybe XEvent)
    -- ^ The next reply, waiting at most so many ms (Nothing: none came). With
    --   the flag set a cancel request also ends the wait, once.
  , xioStatus :: Text -> IO ()                  -- ^ Progress.
  }

data XEvent = XReply !Xfc | XBad !String | XCancel

data DownloadReq = DownloadReq
  { drSources :: ![FilePath]  -- ^ Files and folders here.
  , drDest    :: !String      -- ^ A folder on the terminal's computer ('remoteDest' form).
  }

data UploadReq = UploadReq
  { urSpecs :: ![String]      -- ^ Paths on the terminal's computer, as typed.
  , urInto  :: !FilePath      -- ^ The folder here.
  }

-- | How a session ended: the status line, whether it was a success, and the
-- folders here to re-list with the path to select.
data XferResult = XferResult
  { xrOk     :: !Bool
  , xrMsg    :: !Text
  , xrRefresh :: ![FilePath]
  , xrSelect :: !(Maybe FilePath)
  } deriving (Eq, Show)

-- | At most this many entries in one transfer (files, folders and links).
maxXferEntries :: Int
maxXferEntries = 10000

-- | Unacknowledged bytes (of file data) a download keeps in flight. Bounds
-- what waits in the event loop's queue and the terminal's buffers.
sendWindow :: Int
sendWindow = 512 * 1024

-- | Uploads ask for compression only for files up to this size: the
-- compressed bytes are kept until the file ends and inflated in one go.
maxZipUpload :: Int
maxZipUpload = 8 * 1024 * 1024

-- | How long a session waits for any reply (after permission) before it
-- decides the terminal has stopped answering.
replyTimeoutMs :: Int
replyTimeoutMs = 60000

-- | While the user has not answered kitty's prompt, the status line is
-- refreshed this often (there is no timeout: Esc cancels).
permissionNagMs :: Int
permissionNagMs = 30000

-- | How long a cancel waits for the terminal's acknowledgement.
cancelWaitMs :: Int
cancelWaitMs = 5000

-- | Data chunk size on the wire (the protocol's maximum).
chunkBytes :: Int
chunkBytes = 4096

-- A session's way out: a result now (cancel, refusal, a dead terminal).
newtype Abort = Abort XferResult

fail' :: Text -> XferResult
fail' m = XferResult False m [] Nothing

-- | Wait for the session's own status (no file id): permission. Other
-- sessions' replies and anything else are ignored.
awaitPermission :: XferIO -> String -> Text -> IO (Either Abort ())
awaitPermission io sid verb = go
  where
    go = do
      ev <- xioRecv io True permissionNagMs
      case ev of
        Nothing -> do
          xioStatus io ("Still waiting for the terminal to allow the " <> verb <> " (Esc cancels)")
          go
        -- (kitty sends no CANCELED for a session it has not been allowed
        -- yet, so this cancel waits only briefly)
        Just XCancel -> Left <$> cancelSessionWait 1000 io sid "Transfer cancelled"
        Just (XBad _) -> go
        Just (XReply c)
          | xId c /= sid || xAc c /= AcStatus || not (null (xFid c)) -> go
          | otherwise -> case xfcStatus (xStatus c) of
              StOk -> pure (Right ())
              StCanceled -> pure (Left (Abort (fail' "Transfer cancelled")))
              StErr code msg -> pure (Left (Abort (fail' (refusal code msg))))
              _ -> go

refusal :: String -> String -> Text
refusal code msg
  | code == "EPERM" && null msg = "The terminal refused the transfer"
  | code == "EPERM" = "The terminal refused the transfer: " <> T.pack msg
  | otherwise = "The terminal could not start the transfer: " <> T.pack (errText code msg)

errText :: String -> String -> String
errText code msg
  | null msg = code
  | null code = msg
  | otherwise = msg ++ " (" ++ code ++ ")"

-- | Send @cancel@ and wait for kitty's @CANCELED@, dropping whatever else
-- comes first (the spec asks for that: replies left unread would end up
-- typed into the shell after we quit).
cancelSession :: XferIO -> String -> Text -> IO Abort
cancelSession = cancelSessionWait cancelWaitMs

cancelSessionWait :: Int -> XferIO -> String -> Text -> IO Abort
cancelSessionWait waitMs io sid msg = do
  xioSend io [xfc AcCancel sid]
  t0 <- getMonotonicTime
  let go = do
        now <- getMonotonicTime
        let left = waitMs - round ((now - t0) * 1000)
        if left <= 0 then pure () else do
          ev <- xioRecv io False left
          case ev of
            Nothing -> pure ()
            Just (XReply c) | xId c == sid, xAc c == AcStatus
                            , xfcStatus (xStatus c) == StCanceled -> pure ()
            _ -> go
  go
  pure (Abort (fail' msg))

-- | A session-level error: tell the terminal the session is over (kitty
-- would otherwise hold it until its own timeout) without waiting for its
-- answer, which the reader drops once the session has ended.
abortWith :: XferIO -> String -> Text -> IO Abort
abortWith io sid msg = do
  xioSend io [xfc AcCancel sid]
  pure (Abort (fail' msg))

-- | Throttled progress: at most four lines a second.
newThrottle :: IO (Bool -> Text -> XferIO -> IO ())
newThrottle = do
  ref <- newIORef (0 :: Double)
  pure $ \force t io -> do
    now <- getMonotonicTime
    prev <- readIORef ref
    when (force || now - prev >= 0.25) $ do
      writeIORef ref now
      xioStatus io t

progressText :: String -> Int -> Int -> String -> Integer -> Integer -> Double -> Text
progressText verb i n name done total secs =
  T.pack $ verb ++ " " ++ show i ++ "/" ++ show n ++ " " ++ clip name
        ++ " \x00b7 " ++ humanSize done ++ " of " ++ humanSize total
        ++ (if secs > 0.5 && done > 0 then " \x00b7 " ++ humanSize (round (fromIntegral done / secs)) ++ "/s" else "")
        ++ stop
  where clip s = if length s > 40 then take 39 s ++ "\x2026" else s
        -- an upload's Esc is read only after the data kitty has queued
        -- ahead of it, the rest of this file at most ('xferStopLabel')
        stop | verb == "Uploading" = " \x00b7 Esc stops after this file"
             | otherwise = " \x00b7 Esc cancels"

------------------------------------------------------------------------------
-- Download: here -> the terminal's computer (a "send" session)

data Item
  = IDir  !String !Int !Int                 -- ^ relative path, mode, mtime (ns)
  | IFile !String !FilePath !Integer !Int !Int -- ^ relative path, local path, size, mode, mtime
  | ILink !String !String                   -- ^ relative path, link target

-- | Walk the sources: each top-level entry with everything under it, in an
-- order where a folder comes before its contents. Symbolic links inside a
-- folder go as links (never followed); a top-level one is followed, as the
-- user picked what it points to. Pipes, devices and names that are not
-- UTF-8 are skipped and counted.
scanSources :: [FilePath] -> IO (Either Text ([(String, [Item])], Int))
scanSources srcs = do
  count <- newIORef (0 :: Int)
  skipped <- newIORef (0 :: Int)
  let bump = do
        n <- atomicModifyIORef' count (\k -> (k + 1, k + 1))
        when (n > maxXferEntries) $ throwIO (userError ("more than " ++ show maxXferEntries ++ " files"))
      modeOf p dflt = maybe dflt (\st -> if pstMode st > 0 then pstMode st else dflt) <$> pathStat p
      mtimeOf p = (either (const (-1)) toNs <$> (try (getModificationTime p) :: IO (Either IOException UTCTime)))
      toNs t = floor (utcTimeToPOSIXSeconds t * 1000000000) :: Int
      walk depth rel p = do
        names <- either (const []) id <$> (try (listDirectory p) :: IO (Either IOException [FilePath]))
        fmap concat $ forM (sortOn id names) $ \nm ->
          if not (utf8Name nm) then modifyIORef' skipped (+ 1) >> pure [] else do
            let cp = p </> nm
                r = rel ++ "/" ++ nm
            st <- statEntry cp
            case st of
              Just EntryDir | depth < 64 -> do
                bump
                m <- modeOf cp 0o755
                t <- mtimeOf cp
                (IDir r m t :) <$> walk (depth + 1 :: Int) r cp
              Just (EntryFile sz) -> do
                bump
                m <- modeOf cp 0o644
                t <- mtimeOf cp
                pure [IFile r cp sz m t]
              Just EntryOther -> do
                isLink <- either (const False) id <$> (try (pathIsSymbolicLink cp) :: IO (Either IOException Bool))
                tgt <- if isLink then either (const Nothing) Just <$> (try (getSymbolicLinkTarget cp) :: IO (Either IOException FilePath))
                                 else pure Nothing
                case tgt of
                  Just t | utf8Name t -> bump >> pure [ILink r t]
                  _ -> modifyIORef' skipped (+ 1) >> pure []
              _ -> modifyIORef' skipped (+ 1) >> pure []
  r <- trySync $ forM srcs $ \src0 -> do
    let src = dropTrailingPathSeparator src0
        name = takeFileName src
    when (null name || not (utf8Name name)) $ throwIO (userError ("cannot send " ++ show src0))
    isDir <- doesDirectoryExist src
    bump
    if isDir
      then do
        m <- modeOf src 0o755
        t <- mtimeOf src
        (\xs -> (name, IDir name m t : xs)) <$> walk 0 name src
      else do
        -- follow a top-level link to what it names; only a regular file goes
        real <- either (const src) id <$> (try (canonicalizePath src) :: IO (Either IOException FilePath))
        st <- statEntry real
        case st of
          Just (EntryFile sz) -> do
            m <- modeOf real 0o644
            t <- mtimeOf real
            pure (name, [IFile name real sz m t])
          _ -> throwIO (userError (name ++ " is not a regular file or folder"))
  case r of
    Left e -> pure (Left (T.pack ("Cannot download: " ++ ioMsg e)))
    Right tops -> do
      sk <- readIORef skipped
      pure (Right (tops, sk))
  where
    utf8Name s = not (any (\ch -> ord ch >= 0xDC80 && ord ch <= 0xDCFF) s) && not (any (\ch -> ord ch < 0x20) s)

-- | 'try' that lets asynchronous exceptions (a kill) through.
trySync :: IO a -> IO (Either SomeException a)
trySync act = do
  r <- try act
  case r of
    Left e | Just (_ :: SomeAsyncException) <- fromException e -> throwIO e
    _ -> pure r

ioMsg :: SomeException -> String
ioMsg e = case fromException e of
  Just (ioe :: IOException) -> let s = show ioe in drop 1 (dropWhile (/= ':') s) `orIf` s
  Nothing -> show e
  where orIf a b = let a' = dropWhile isSpace a in if null a' then b else a'

-- | Download the sources into @drDest@ on the terminal's computer.
runDownload :: XferIO -> String -> DownloadReq -> IO XferResult
runDownload io sid req = do
  scanned <- scanSources (drSources req)
  case scanned of
    Left msg -> pure (fail' msg)
    Right (tops, skipped) -> do
      let items = concatMap snd tops
          files = [ i | i@IFile {} <- items ]
          total = sum [ sz | IFile _ _ sz _ _ <- files ]
          nFiles = length files
      xioStatus io "Waiting for the terminal to allow the download (Esc cancels)"
      xioSend io [xfc AcSend sid]
      perm <- awaitPermission io sid "download"
      case perm of
        Left (Abort r) -> pure r
        Right () -> do
          xioStatus io "Checking which names are free on this computer\x2026"
          named <- probeNames io sid (drDest req) (map fst tops)
          case named of
            Left (Abort r) -> pure r
            Right names -> do
              r <- streamItems io sid (drDest req) names items nFiles total
              case r of
                Left (Abort res) -> pure res
                Right (failures, okFiles, bytes) -> do
                  xioSend io [xfc AcFinish sid]
                  let where_ = T.pack (drDest req)
                      what = case (tops, M.toList names) of
                        ([_], [(orig, new)]) | orig == new -> T.pack orig <> " to " <> where_
                                             | otherwise -> T.pack orig <> " to " <> where_ <> " as " <> T.pack new
                        _ -> T.pack (plural okFiles "file") <> " (" <> T.pack (humanSize bytes) <> ") to " <> where_
                      renamed = [ new | (orig, new) <- M.toList names, orig /= new ]
                      extra = (if length tops > 1 && not (null renamed)
                                 then "; renamed " <> T.intercalate ", " (map T.pack (take 3 renamed)) else "")
                              <> (if skipped > 0 then "; skipped " <> T.pack (plural skipped "special file") else "")
                  pure $ case failures of
                    [] -> XferResult True ("Downloaded " <> what <> extra) [] Nothing
                    ((n, m) : _) -> XferResult False
                      ("Downloaded " <> T.pack (show okFiles) <> " of " <> T.pack (show nFiles)
                       <> " files to " <> where_ <> "; " <> T.pack n <> ": " <> T.pack m
                       <> (if length failures > 1 then " (and " <> T.pack (show (length failures - 1)) <> " more)" else ""))
                      [] Nothing

plural :: Int -> String -> String
plural n w = show n ++ " " ++ w ++ (if n == 1 then "" else "s")

-- | Pick each top-level name's destination on the terminal's computer
-- without overwriting anything there. The protocol has no "does it exist",
-- but kitty answers a @file@ command (before any data, which we never send
-- for a probe) with @STARTED@ and the existing file's size, or -1 when
-- there is none, and refuses a regular file over a folder with @EISDIR@ --
-- creating nothing either way. Candidates are tried in rounds, all items at
-- once, with the 'duplicateName' series.
probeNames :: XferIO -> String -> String -> [String] -> IO (Either Abort (M.Map String String))
probeNames io sid dest names0 = round_ (1 :: Int) S.empty M.empty [ (n, 0 :: Int) | n <- names0 ]
  where
    cand n 0 = n
    cand n k = takeFileName (duplicateName k ("d" </> n))
    round_ _ _ done [] = pure (Right done)
    round_ r chosen done pending
      | r > 60 = pure (Left (Abort (fail' "Could not find a free name on this computer")))
      | otherwise = do
          -- skip candidates this transfer already took
          let pick (n, k) = let k' = head [ j | j <- [k ..], not (cand n j `S.member` chosen) ] in (n, k')
              pending' = map pick pending
              probes = [ (("p" ++ show r ++ "-" ++ show i), (n, k)) | (i, (n, k)) <- zip [(0 :: Int) ..] pending' ]
          xioSend io [ (xfc AcFile sid) { xFid = fid, xName = joinRemote dest (cand n k) } | (fid, (n, k)) <- probes ]
          res <- collect (M.fromList probes) M.empty
          case res of
            Left a -> pure (Left a)
            Right answers -> do
              -- free ones are taken in order, so two items never land on one name
              let step (ch, dn, again) (fid, (n, k)) = case M.lookup fid answers of
                    Just True | not (cand n k `S.member` ch) -> (S.insert (cand n k) ch, M.insert n (cand n k) dn, again)
                    Just _ -> (ch, dn, again ++ [(n, k + 1)])
                    Nothing -> (ch, dn, again)
                  (chosen', done', again') = foldl step (chosen, done, []) probes
              round_ (r + 1) chosen' done' again'
    -- fid -> free?  (an error other than "it is a folder" ends the transfer)
    collect want got
      | M.size got >= M.size want = pure (Right got)
      | otherwise = do
          ev <- xioRecv io True replyTimeoutMs
          case ev of
            Nothing -> Left <$> cancelSession io sid "The terminal stopped answering"
            Just XCancel -> Left <$> cancelSession io sid "Transfer cancelled"
            Just (XBad _) -> collect want got
            Just (XReply c)
              | xId c /= sid || xAc c /= AcStatus -> collect want got
              | null (xFid c) -> case xfcStatus (xStatus c) of
                  StErr code msg -> Left <$> abortWith io sid (T.pack ("The download failed: " ++ errText code msg))
                  StCanceled -> pure (Left (Abort (fail' "Transfer cancelled")))
                  _ -> collect want got
              | not (M.member (xFid c) want) -> collect want got
              | otherwise -> case xfcStatus (xStatus c) of
                  StStarted -> collect want (M.insert (xFid c) (xSize c < 0) got)
                  StOk -> collect want (M.insert (xFid c) (xSize c < 0) got)
                  StErr "EISDIR" _ -> collect want (M.insert (xFid c) False got)
                  StErr code msg -> Left <$> cancelSession io sid
                    (T.pack ("Cannot write " ++ maybe "" (\(n, _) -> n ++ " ") (M.lookup (xFid c) want)
                             ++ "on this computer: " ++ errText code msg))
                  _ -> collect want got

-- Per-file acknowledgement state while streaming.
data Ack = Ack { akName :: !String, akSent :: !Int, akAcked :: !Int, akFile :: !Bool, akEnded :: !Bool }

streamItems :: XferIO -> String -> String -> M.Map String String -> [Item] -> Int -> Integer
            -> IO (Either Abort ([(String, String)], Int, Integer))
streamItems io sid dest names items nFiles total = do
  acks <- newIORef (M.empty :: M.Map String Ack)
  failures <- newIORef ([] :: [(String, String)])
  okFiles <- newIORef (0 :: Int)
  ackedDone <- newIORef (0 :: Integer)      -- bytes of finished files
  fileIx <- newIORef (0 :: Int)
  curName <- newIORef ""
  t0 <- getMonotonicTime
  progress <- newThrottle
  let remote rel = joinRemote dest (rename rel)
      rename rel = let (top, rest) = break (== '/') rel in fromMaybe top (M.lookup top names) ++ rest
      inFlight = do
        m <- readIORef acks
        pure (sum [ akSent a - akAcked a | a <- M.elems m, not (akEnded a && akSent a == akAcked a) ])
      bytesNow = do
        m <- readIORef acks
        d <- readIORef ackedDone
        pure (d + fromIntegral (sum [ akAcked a | a <- M.elems m ]))
      report force = do
        i <- readIORef fileIx
        nm <- readIORef curName
        b <- bytesNow
        now <- getMonotonicTime
        progress force (progressText "Downloading" (max 1 i) (max 1 nFiles) nm b total (now - t0)) io
      settle fid ok msg = do
        m <- readIORef acks
        case M.lookup fid m of
          Nothing -> pure ()
          Just a -> do
            modifyIORef' acks (M.delete fid)
            when (akFile a) $ modifyIORef' ackedDone (+ fromIntegral (if ok then akSent a else akAcked a))
            if ok then when (akFile a) (modifyIORef' okFiles (+ 1))
                  else modifyIORef' failures (++ [(akName a, msg)])
      -- handle one reply; Left ends the session
      handle ev = case ev of
        Nothing -> Left <$> cancelSession io sid "The terminal stopped answering"
        Just XCancel -> Left <$> cancelSession io sid "Transfer cancelled"
        Just (XBad _) -> pure (Right ())
        Just (XReply c)
          | xId c /= sid || xAc c /= AcStatus -> pure (Right ())
          | null (xFid c) -> case xfcStatus (xStatus c) of
              StErr code msg -> Left <$> abortWith io sid (T.pack ("The download failed: " ++ errText code msg))
              StCanceled -> pure (Left (Abort (fail' "Transfer cancelled")))
              _ -> pure (Right ())
          | otherwise -> do
              let fid = xFid c
              case xfcStatus (xStatus c) of
                StProgress -> modifyIORef' acks (M.adjust (\a -> a { akAcked = max (akAcked a) (min (akSent a) (xSize c)) }) fid)
                StOk -> settle fid True ""
                StErr code msg -> settle fid False (errText code msg)
                _ -> pure ()
              report False
              pure (Right ())
      -- wait while more than the window is in flight
      throttle = do
        n <- inFlight
        if n <= sendWindow then pure (Right ()) else do
          ev <- xioRecv io True replyTimeoutMs
          r <- handle ev
          either (pure . Left) (const throttle) r
      -- drain replies that are already waiting, without blocking
      drainNow = do
        ev <- xioRecv io True 0
        case ev of
          Nothing -> pure (Right ())
          Just _ -> handle ev >>= either (pure . Left) (const drainNow)
      register fid name isFile = modifyIORef' acks (M.insert fid (Ack name 0 0 isFile False))
      sendItem (k, it) = case it of
        IDir rel m t -> do
          let fid = "d" ++ show k
          register fid rel False
          modifyIORef' acks (M.adjust (\a -> a { akEnded = True }) fid)
          xioSend io [ (xfc AcFile sid) { xFid = fid, xFt = FtDirectory, xName = remote rel, xPerm = m, xMtime = t } ]
          pure (Right ())
        ILink rel tgt -> do
          let fid = "l" ++ show k
          register fid rel False
          modifyIORef' acks (M.adjust (\a -> a { akEnded = True }) fid)
          xioSend io [ (xfc AcFile sid) { xFid = fid, xFt = FtSymlink, xName = remote rel }
                     , (xfc AcEndData sid) { xFid = fid, xData = encodeUtf8S ("path:" ++ tgt) } ]
          pure (Right ())
        IFile rel path sz m t -> mask $ \restore -> do
          let fid = "f" ++ show k
              zipIt = sz > 4096
          modifyIORef' fileIx (+ 1)
          writeIORef curName (takeFileName rel)
          -- opened before anything is sent: an unreadable file makes nothing there
          -- (safe calls, not a Handle: a read stalled in the kernel must not
          -- stop the rest of the program; see 'Cmedit.Term.RawFile'). Opened
          -- masked, so a kill cannot land between the open and the close
          -- being promised.
          opened <- trySync (rawOpenRead path)
          case opened of
            Left e -> do
              modifyIORef' failures (++ [(rel, "could not read it: " ++ ioMsg e)])
              pure (Right ())
            Right h -> (`finally` (() <$ (try (rawClose h) :: IO (Either IOException ())))) $ restore $ do
              register fid rel True
              xioSend io [ (xfc AcFile sid) { xFid = fid, xName = remote rel, xPerm = m, xMtime = t
                                            , xSize = fromIntegral sz, xZip = if zipIt then ZZlib else ZNone } ]
              report True
              sendFile rel fid zipIt h
      -- The protocol has no way to drop one file of a session, so a read
      -- error part way ends the file there (a valid stream if compressed)
      -- and says plainly that a partial copy is left on the other side.
      -- Once the terminal reports an error for the file (its ack is gone),
      -- nothing more of it is read or sent.
      sendFile rel fid zipIt h = loop zStart
        where
          loop zs = do
            w <- throttle
            alive <- M.member fid <$> readIORef acks
            case w of
              Left a -> pure (Left a)
              Right () | not alive -> pure (Right ())
              Right () -> do
                got <- trySync (rawRead h zPieceSize)
                case got of
                  Left e -> do
                    xioSend io (chunksOf fid (if zipIt then zFinish zs else BS.empty) True)
                    modifyIORef' acks (M.delete fid)
                    modifyIORef' failures (++ [(rel, "could not read all of it (" ++ ioMsg e
                                                     ++ "); a partial copy may be left there")])
                    pure (Right ())
                  Right piece
                    | BS.null piece -> do
                        let tailBytes = if zipIt then zFinish zs else BS.empty
                        xioSend io (chunksOf fid tailBytes True)
                        modifyIORef' acks (M.adjust (\a -> a { akEnded = True }) fid)
                        pure (Right ())
                    | otherwise -> do
                        let (zs', out) = if zipIt then zFeed zs piece else (zs, piece)
                        xioSend io (chunksOf fid out False)
                        modifyIORef' acks (M.adjust (\a -> a { akSent = akSent a + BS.length piece }) fid)
                        d <- drainNow
                        either (pure . Left) (const (loop zs')) d
      chunksOf fid bytes final
        | BS.null bytes = [ (xfc AcEndData sid) { xFid = fid } | final ]
        | otherwise =
            let cs = splitN chunkBytes bytes
                lastIx = length cs - 1
            in [ (xfc (if final && i == lastIx then AcEndData else AcData) sid) { xFid = fid, xData = c }
               | (i, c) <- zip [0 ..] cs ]
      go [] = pure (Right ())
      go (x : xs) = do
        r <- sendItem x
        case r of
          Left a -> pure (Left a)
          Right () -> go xs
      -- after the last item: wait for every file's final OK
      finish = do
        m <- readIORef acks
        if M.null m then pure (Right ()) else do
          ev <- xioRecv io True replyTimeoutMs
          r <- handle ev
          either (pure . Left) (const finish) r
  r <- go (zip [(1 :: Int) ..] items)
  r2 <- either (pure . Left) (const finish) r
  case r2 of
    Left a -> pure (Left a)
    Right () -> do
      fs <- readIORef failures
      ok <- readIORef okFiles
      b <- readIORef ackedDone
      pure (Right (fs, ok, b))

splitN :: Int -> BS.ByteString -> [BS.ByteString]
splitN n b
  | BS.length b <= n = [b]
  | otherwise = let (h, t) = BS.splitAt n b in h : splitN n t

encodeUtf8S :: String -> BS.ByteString
encodeUtf8S = TE.encodeUtf8 . T.pack

------------------------------------------------------------------------------
-- Upload: the terminal's computer -> here (a "receive" session)

-- One listed entry, with where it goes here.
data Entry = Entry
  { enId    :: !String      -- ^ the terminal's id for it (its @status@ field)
  , enName  :: !String      -- ^ its absolute path there
  , enType  :: !FType
  , enSize  :: !Int
  , enMtime :: !Int
  , enPerm  :: !Int
  , enParent :: !String
  , enLinkTo :: !String     -- ^ for a hard link: the id of the file it is
  }

-- | Upload @urSpecs@ into @urInto@.
runUpload :: XferIO -> String -> UploadReq -> IO XferResult
runUpload io sid req = do
  let specs = urSpecs req
      into = urInto req
  xioStatus io "Waiting for the terminal to allow the upload (Esc cancels)"
  xioSend io ((xfc AcReceive sid) { xSize = length specs }
              : [ (xfc AcFile sid) { xFid = show i, xName = s } | (i, s) <- zip [(0 :: Int) ..] specs ])
  perm <- awaitPermission io sid "upload"
  case perm of
    Left (Abort r) -> pure r
    Right () -> do
      xioStatus io "Listing the files to upload\x2026"
      listing <- collectListing io sid specs
      case listing of
        Left (Abort r) -> pure r
        Right (entries, specErrs) -> do
          planned <- planUpload into entries
          case planned of
            Left msg -> do
              Abort r <- cancelSession io sid msg
              pure r
            Right (dirs, files, links, skipped) -> do
              r <- receiveAll io sid into dirs files links (length specs)
              either (const (pure ())) (const (xioSend io [xfc AcFinish sid])) r
              let roots = [ p | (p, top) <- dirs, top ] ++ [ p | (p, e) <- files, enParent e == "" ]
                  firstRoot = case roots of { (p : _) -> Just p; [] -> Nothing }
                  specNote = case specErrs of
                    [] -> ""
                    ((s, m) : more) -> "; " <> T.pack s <> ": " <> T.pack m
                                     <> (if null more then "" else " (and " <> T.pack (show (length more)) <> " more)")
                  skipNote = if skipped > 0 then "; skipped " <> T.pack (plural skipped "link or bad name") else ""
              pure $ case r of
                Left (Abort res) -> res { xrRefresh = [into] }
                Right (ok, bytes, fails) ->
                  let base = case (roots, ok) of
                        ([p], 1) | null fails -> "Uploaded " <> T.pack (takeFileName p) <> " (" <> T.pack (humanSize bytes) <> ")"
                        _ -> "Uploaded " <> T.pack (plural ok "file") <> " (" <> T.pack (humanSize bytes) <> ")"
                      failNote = case fails of
                        [] -> ""
                        ((n, m) : more) -> "; " <> T.pack n <> ": " <> T.pack m
                                         <> (if null more then "" else " (and " <> T.pack (show (length more)) <> " more)")
                      good = null fails && null specErrs
                      msg = if ok == 0 && not good
                              then "Nothing uploaded" <> failNote <> specNote <> skipNote
                              else base <> failNote <> specNote <> skipNote
                  in XferResult good msg [into] firstRoot

-- | The terminal's listing of what the specs name: entries, and the specs it
-- could not read. Ends at its @OK@ (which carries its home folder, unused).
collectListing :: XferIO -> String -> [String] -> IO (Either Abort ([Entry], [(String, String)]))
collectListing io sid specs = go [] [] (0 :: Int) (0 :: Int)
  where
    specName fid = case reads fid of
      [(i, "")] | i >= 0, i < length specs -> specs !! i
      _ -> fid
    go es errs n bytes = do
      ev <- xioRecv io True replyTimeoutMs
      case ev of
        Nothing -> Left <$> cancelSession io sid "The terminal stopped answering"
        Just XCancel -> Left <$> cancelSession io sid "Transfer cancelled"
        Just (XBad _) -> go es errs n bytes
        Just (XReply c)
          | xId c /= sid -> go es errs n bytes
          | xAc c == AcFile ->
              let nameBytes = utf8Len (xName c)
                  bytes' = bytes + nameBytes + BS.length (xData c)
                  -- a name past the spec's 4096 bytes places nowhere (skipped)
                  name = if nameBytes > maxListedName then "" else xName c
              in if n >= maxXferEntries
                then Left <$> cancelSession io sid (T.pack ("More than " ++ show maxXferEntries ++ " files to upload"))
                else if bytes' > maxListingBytes
                then Left <$> cancelSession io sid "The terminal's list of files was too large"
                else go (Entry (xStatus c) name (xFt c) (xSize c) (xMtime c) (xPerm c) (xParent c)
                               (if xFt c == FtLink then decodeUtf8Lenient (xData c) else "") : es) errs (n + 1) bytes'
          | xAc c == AcStatus, not (null (xFid c)) -> case xfcStatus (xStatus c) of
              StErr code msg -> go es ((specName (xFid c), errText code msg) : errs) n bytes
              _ -> go es errs n bytes
          | xAc c == AcStatus -> case xfcStatus (xStatus c) of
              StOk -> pure (Right (reverse es, reverse errs))
              StCanceled -> pure (Left (Abort (fail' "Transfer cancelled")))
              StErr code msg
                | not (null errs) && null es -> Left <$> abortWith io sid (T.pack ("Nothing uploaded: " ++ fst (head errs) ++ ": " ++ snd (head errs)))
                | otherwise -> Left <$> abortWith io sid (T.pack ("The upload failed: " ++ errText code msg))
              _ -> go es errs n bytes
          | otherwise -> go es errs n bytes

-- | The longest name a listing may give (the protocol's limit on paths).
maxListedName :: Int
maxListedName = 4096

-- | All the names (and link data) of one listing together.
maxListingBytes :: Int
maxListingBytes = 8 * 1024 * 1024

utf8Len :: String -> Int
utf8Len = BS.length . TE.encodeUtf8 . T.pack

decodeUtf8Lenient :: BS.ByteString -> String
decodeUtf8Lenient = T.unpack . TE.decodeUtf8With (\_ _ -> Just '\xfffd')

-- | Where every entry goes here: folders (with whether each is a top-level
-- one), regular files, hard links (copied from their file afterwards), and a
-- count of what is skipped (symbolic links, unsafe names, orphans,
-- duplicates). Top-level names avoid what is in the folder already; below
-- them everything is new.
planUpload :: FilePath -> [Entry] -> IO (Either Text ([(FilePath, Bool)], [(FilePath, Entry)], [(FilePath, Entry)], Int))
planUpload into entries = do
  exists <- doesDirectoryExist into
  if not exists then pure (Left (T.pack ("The folder " ++ into ++ " is gone"))) else do
    let byId = M.fromList [ (enId e, e) | e <- entries, not (null (enId e)) ]
        roots = [ e | e <- entries, null (enParent e) ]
    -- top-level names, avoiding what exists here and each other
    (rootMap, _) <- foldM (\(m, taken) e -> case safeEntryName (remoteBaseName (enName e)) of
                             Nothing -> pure (m, taken)
                             Just nm -> do
                               p <- freeLocal into nm taken
                               pure (M.insert (enId e) p m, S.insert p taken))
                          (M.empty, S.empty) roots
    -- below the roots: the parent's place plus a checked name; parents must be folders
    let place :: Int -> Entry -> Maybe FilePath
        place depth e
          | depth > 256 = Nothing
          | null (enParent e) = M.lookup (enId e) rootMap
          | otherwise = do
              par <- M.lookup (enParent e) byId
              if enType par /= FtDirectory then Nothing else do
                pp <- place (depth + 1) par
                nm <- safeEntryName (remoteBaseName (enName e))
                pure (pp </> nm)
        placed = [ (e, place 0 e) | e <- entries ]
        -- one entry per local path: a repeated name is skipped
        dedupe (seen, acc) (e, Just p) | not (p `S.member` seen) = (S.insert p seen, (p, e) : acc)
        dedupe (seen, acc) _ = (seen, acc)
        (_, kept) = foldl dedupe (S.empty, []) placed
        keptIn = reverse kept
        dirs = sortOn (length . fst) [ (p, null (enParent e)) | (p, e) <- keptIn, enType e == FtDirectory ]
        files = [ (p, e) | (p, e) <- keptIn, enType e == FtRegular ]
        links = [ (p, e) | (p, e) <- keptIn, enType e == FtLink ]
        skipped = length entries - length dirs - length files - length links
    pure (Right (dirs, files, links, skipped))

-- | The first of @name@, then its 'duplicateName' series, that is free in
-- @dir@ (on disk and in @taken@).
freeLocal :: FilePath -> String -> S.Set FilePath -> IO FilePath
freeLocal dir name taken = go (0 :: Int)
  where
    go k = do
      let p = if k == 0 then dir </> name else takeDirectory (dir </> name) </> takeFileName (duplicateName k (dir </> name))
      busy <- if p `S.member` taken then pure True else pathTaken p
      if busy && k < 999 then go (k + 1) else pure p

-- | Create the folders, then fetch each file in turn into a temporary and
-- rename it into place, then make the hard links as copies.
receiveAll :: XferIO -> String -> FilePath -> [(FilePath, Bool)] -> [(FilePath, Entry)] -> [(FilePath, Entry)] -> Int
           -> IO (Either Abort (Int, Integer, [(String, String)]))
receiveAll io sid into dirs files links _nSpecs = do
  fails <- newIORef ([] :: [(String, String)])
  okRef <- newIORef (0 :: Int)
  doneBytes <- newIORef (0 :: Integer)
  t0 <- getMonotonicTime
  progress <- newThrottle
  let total = sum [ fromIntegral (max 0 (enSize e)) | (_, e) <- files ] :: Integer
      nFiles = length files
      rel p = drop (length into + 1) p
      failed p m = modifyIORef' fails (++ [(rel p, m)])
  -- folders: a top-level one was free when planned; it must still be
  forM_ dirs $ \(p, top) -> do
    r <- try (if top then createDirectory p else createDirectoryIfMissing False p)
    case r of
      Left (e :: IOException) -> failed p ("could not create the folder: " ++ ioMsg (toException' e))
      Right () -> pure ()
  let fetch [] = pure (Right ())
      fetch ((k, (p, e)) : rest) = do
        dirOk <- doesDirectoryExist (takeDirectory p)
        if not dirOk then failed p "its folder could not be created" >> fetch rest else do
          r <- fetchOne k p e
          case r of
            Left a -> pure (Left a)
            Right () -> fetch rest
      fetchOne k p e = do
        let fid = "u" ++ show (k :: Int)
            zipIt = enSize e > 4096 && enSize e <= maxZipUpload
            listed = fromIntegral (max 0 (enSize e)) :: Integer
        -- the temporary first (created exclusively, so nothing planted under
        -- a predictable name is followed or reused), then the request.
        -- Created and handed its cleanup masked: a kill in between would
        -- leave the descriptor open and the part file behind.
        mask $ \restore -> do
         opened <- trySync (createPart p)
         case opened of
          Left ex -> restore $ do
            Abort r <- cancelSession io sid (T.pack ("Could not write " ++ takeFileName p ++ ": " ++ ioMsg ex))
            pure (Left (Abort r))
          Right (tmp, h0) -> do
           -- closed exactly once, whichever way the file ends: a second
           -- close could close a descriptor some other thread has opened since
           closedRef <- newIORef False
           let closeH = do
                 already <- atomicModifyIORef' closedRef (\c -> (True, c))
                 unless already (rawClose h0)
           (`onException` ((try closeH :: IO (Either IOException ())) >> removeQuietly tmp)) $ restore $ do
            xioSend io [ (xfc AcFile sid) { xFid = fid, xName = enName e, xZip = if zipIt then ZZlib else ZNone } ]
            got <- newIORef (0 :: Integer)
            let progressNow force = do
                  d <- readIORef doneBytes
                  g <- readIORef got
                  now <- getMonotonicTime
                  progress force (progressText "Uploading" k nFiles (takeFileName p) (d + g) total (now - t0)) io
            progressNow True
            -- (a failed close is a failed write: the data may not be there)
            res0 <- trySync $ (<* closeH) $ (`onException` (try closeH :: IO (Either IOException ()))) $ do
              zbuf <- newIORef ([] :: [BS.ByteString], 0 :: Int)
              let h = h0
                  loop = do
                    ev <- xioRecv io True replyTimeoutMs
                    case ev of
                      Nothing -> Left . Left <$> cancelSession io sid "The terminal stopped answering"
                      Just XCancel -> Left . Left <$> cancelSession io sid "Transfer cancelled"
                      Just (XBad _) -> loop
                      Just (XReply c)
                        | xId c /= sid -> loop
                        | xAc c == AcStatus, null (xFid c) -> case xfcStatus (xStatus c) of
                            StErr code msg -> Left . Left <$> abortWith io sid (T.pack ("The upload failed: " ++ errText code msg))
                            StCanceled -> pure (Left (Left (Abort (fail' "Transfer cancelled"))))
                            _ -> loop
                        | xFid c /= fid -> loop
                        -- kitty ends the whole session after an error on a file
                        | xAc c == AcStatus -> case xfcStatus (xStatus c) of
                            StErr code msg -> Left . Left <$> abortWith io sid (T.pack
                                                ("The upload stopped at " ++ takeFileName p ++ ": " ++ errText code msg))
                            _ -> loop
                        | xAc c == AcData || xAc c == AcEndData -> do
                            let d = xData c
                                n = fromIntegral (BS.length d) :: Integer
                            g0 <- readIORef got
                            if not zipIt && g0 + n > listed
                              -- more than it listed: never more on disk than promised
                              then Left . Left <$> cancelSession io sid (T.pack
                                     ("The terminal sent more of " ++ takeFileName p ++ " than it listed"))
                              else do
                                room <- if zipIt
                                  then do
                                    (bs, m) <- readIORef zbuf
                                    if m + BS.length d > maxZipUpload + maxZipUpload `div` 2 + 65536
                                      then pure False
                                      else writeIORef zbuf (d : bs, m + BS.length d) >> pure True
                                  else rawWrite h d >> pure True
                                writeIORef got (g0 + n)
                                progressNow False
                                if not room then skipRest "the compressed data was larger than the file"
                                else if xAc c == AcEndData
                                  then if zipIt
                                         then do
                                           (bs, _) <- readIORef zbuf
                                           case unzipChecked (BS.concat (reverse bs)) (enSize e) of
                                             Left m -> pure (Left (Right m))
                                             Right out -> rawWrite h out >> pure (Right ())
                                         else if g0 + n /= listed
                                           then pure (Left (Right ("it arrived incomplete (" ++ humanSize (g0 + n)
                                                                   ++ " of " ++ humanSize listed ++ ")")))
                                           else pure (Right ())
                                  else loop
                        | otherwise -> loop
                  -- abandon this file: read its remaining data and drop it
                  skipRest m = do
                    ev <- xioRecv io True replyTimeoutMs
                    case ev of
                      Nothing -> Left . Left <$> cancelSession io sid "The terminal stopped answering"
                      Just XCancel -> Left . Left <$> cancelSession io sid "Transfer cancelled"
                      Just (XReply c) | xId c == sid, xFid c == fid, xAc c == AcEndData -> pure (Left (Right m))
                                      | xId c == sid, xFid c == fid, xAc c == AcStatus -> pure (Left (Right m))
                      _ -> skipRest m
              loop
            res <- case res0 of
              Right v -> pure v
              Left ex -> do
                Abort r <- cancelSession io sid (T.pack ("Could not write " ++ takeFileName p ++ ": " ++ ioMsg ex))
                pure (Left (Left (Abort r)))
            case res of
              Left (Left a) -> removeQuietly tmp >> pure (Left a)
              Left (Right m) -> removeQuietly tmp >> failed p m >> pure (Right ())
              Right () -> do
                -- the real name only now; a top-level name taken meanwhile moves on
                final <- if takeDirectory p == into
                           then do taken <- pathTaken p
                                   if taken then freeLocal into (takeFileName p) S.empty else pure p
                           else pure p
                mv <- try (renameNoReplaceSafe tmp final)
                case mv of
                  Left (ex :: IOException) -> do
                    removeQuietly tmp
                    failed p ("could not save it: " ++ ioMsg (toException' ex))
                  Right () -> do
                    applyTimes final (enMtime e)
                    applyExec final (enPerm e)
                    sz <- either (const 0) id <$> (try (getFileSize final) :: IO (Either IOException Integer))
                    modifyIORef' doneBytes (+ sz)
                    modifyIORef' okRef (+ 1)
                pure (Right ())
  r <- fetch (zip [1 ..] files)
  case r of
    Left (Abort res) -> do
      ok <- readIORef okRef
      pure (Left (Abort (if ok > 0 then res { xrMsg = xrMsg res <> " (" <> T.pack (plural ok "file") <> " uploaded)" } else res)))
    Right () -> do
      -- hard links: a copy of the file they share, when it arrived
      let byId = M.fromList [ (enId e, p) | (p, e) <- files ]
      forM_ links $ \(p, e) -> case M.lookup (enLinkTo e) byId of
        Just src -> do
          ok <- doesFileExist src
          if not ok then failed p "the file it links to did not arrive" else do
            c <- try (copyFile src p)
            case c of
              Left (ex :: IOException) -> failed p (ioMsg (toException' ex))
              Right () -> modifyIORef' okRef (+ 1)
        Nothing -> failed p "the file it links to was not sent"
      ok <- readIORef okRef
      b <- readIORef doneBytes
      fs <- readIORef fails
      pure (Right (ok, b, fs))

toException' :: IOException -> SomeException
toException' = toException

-- | A compressed upload: inflate (bounded) and check the result against the
-- stream's Adler-32 and the size the terminal listed.
unzipChecked :: BS.ByteString -> Int -> Either String BS.ByteString
unzipChecked z expect
  | BS.length z < 6 = Left "the compressed data was cut short"
  | otherwise = case inflateDyn z 2 (max 0 expect + 1) of
      Left m -> Left ("bad compressed data (" ++ m ++ ")")
      Right out
        | BS.length out /= expect -> Left "it changed while it was being sent"
        | adler32 out /= trailer -> Left "the compressed data was damaged"
        | otherwise -> Right out
  where
    trailer = foldl (\a b -> a * 256 + fromIntegral b) (0 :: Word32) (BS.unpack (BS.drop (BS.length z - 4) z))

-- | Is a name taken here? A dangling symbolic link counts (it is a name;
-- 'doesPathExist' follows it and says no).
pathTaken :: FilePath -> IO Bool
pathTaken p = do
  e <- either (const False) id <$> (try (doesPathExist p) :: IO (Either IOException Bool))
  if e then pure True
    else either (const False) id <$> (try (pathIsSymbolicLink p) :: IO (Either IOException Bool))

-- | A part file to receive @p@ into: created exclusively (@O_EXCL@, mode
-- 0666 less the umask, as any new file), under the first of the hidden
-- working names ('tempName') that is free.
createPart :: FilePath -> IO (FilePath, RawFile)
createPart p = go 0
  where
    go n = do
      let tmp = tempName p "part" n
      r <- try (rawCreateNew tmp)
      case r of
        Right h -> pure (tmp, h)
        Left e | isAlreadyExistsError e && n < maxPartTries -> go (n + 1)
               | otherwise -> throwIO e

-- | How many taken part names 'createPart' steps past before giving up.
maxPartTries :: Int
maxPartTries = 100

removeQuietly :: FilePath -> IO ()
removeQuietly p = removeFileSafe p `catch` \(_ :: IOException) -> pure ()

applyTimes :: FilePath -> Int -> IO ()
applyTimes p ns
  | ns < 0 = pure ()
  | otherwise = setModificationTime p (posixSecondsToUTCTime (fromIntegral ns / 1000000000))
                  `catch` \(_ :: IOException) -> pure ()

-- | The portable part of a mode: the owner's execute bit.
applyExec :: FilePath -> Int -> IO ()
applyExec p m
  | m < 0 || m `div` 64 `mod` 2 == 0 = pure ()
  | otherwise = (getPermissions p >>= \ps -> setPermissions p (setOwnerExecutable True ps))
                  `catch` \(_ :: IOException) -> pure ()
