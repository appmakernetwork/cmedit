-- | The POSIX platform layer: raw mode (via the @termios@ API exposed by the
-- @unix@ package), window-size queries (via a tiny @ioctl@ C helper), signal
-- wiring, the hot-path filesystem stat, pseudo-terminals, and the Unix domain
-- control socket. This module has a Windows twin under @platform/windows@ with
-- the identical export list; the build picks one.
module Cmedit.Term
  ( -- * Raw mode
    setRawMode
  , restoreTermAttrs
  , withRawMode
  , SavedTerm
    -- * Size
  , getTerminalSize
  , getTerminalPixels
  , isTerminal
    -- * Signals
  , installResizeHandler
  , installInterruptHandlers
    -- * Handle setup
  , configureHandles
    -- * Directory-walk stat
  , EntryStat(..)
  , statEntry
  , listStat
    -- * File-system calls that may block (safe FFI)
  , RawFile
  , rawOpenRead
  , rawCreateNew
  , rawRead
  , rawWrite
  , rawClose
  , removeFileSafe
  , removeDirSafe
  , renamePathSafe
  , renameNoReplaceSafe
  , FileIdentity
  , pathIdentity
    -- * Child processes
  , killProcessTree
    -- * Private files
  , setPrivateMode
  , setPrivateFileMode
  , pathStat
  , currentUid
  , hostName
  , mkdirPrivate
  , writeNewPrivate
    -- * Local graphics transfer (kitty t=s / t=t)
  , KittyLocalKind(..)
  , writeKittyLocal
  , unlinkKittyLocal
    -- * Pseudo-terminal
  , Pty
  , ptySupported
  , ptySpawn
  , ptyRead
  , ptyWrite
  , ptyResize
  , ptyPid
  , ptyForeground
  , ptySignal
  , ptySignalGroup
  , ptyGroupAlive
  , ptyReap
  , ptyClose
  , procClockTicks
    -- * Control socket
  , CtlServer
  , ctlListen
  , ctlAccept
  , ctlCloseServer
  , ctlConnect
  ) where

import Control.Concurrent
  ( MVar, ThreadId, modifyMVar, newMVar, readMVar, threadDelay
  , threadWaitRead, threadWaitWrite, withMVar )
import Control.Exception (SomeException, bracket, finally, throwTo, try, AsyncException(UserInterrupt))
import Control.Monad (unless, void, when)
import Data.Bits ((.&.), shiftR)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BSI
import qualified Data.ByteString.Unsafe as BU
import Data.IORef (IORef, atomicModifyIORef', newIORef)
import Data.Maybe (isJust)
import Data.Word (Word8)
import Foreign.C.Error
  ( Errno(..), errnoToIOError, eINTR, getErrno, throwErrno, throwErrnoIfMinus1Retry
  , throwErrnoPath )
import Foreign.C.String (CString, withCString)
import Foreign.C.Types (CInt(..), CSize(..))
import Foreign.Marshal.Alloc (alloca, allocaBytes)
import Foreign.Marshal.Array (withArray0)
import Foreign.Marshal.Utils (withMany)
import Foreign.Ptr (Ptr, castPtr, nullPtr, plusPtr)
import Foreign.Storable (peek)
import GHC.Clock (getMonotonicTimeNSec)
import GHC.Conc.IO (closeFdWith)
import GHC.IO.Exception (IOErrorType(InappropriateType))
import Numeric (showHex)
import System.Directory (findExecutable, removeFile)
import Data.Time.Clock (UTCTime)
import Data.Time.Clock.POSIX (posixSecondsToUTCTime)
import System.Environment (lookupEnv)
import System.IO
import System.IO.Error (eofErrorType, ioeSetErrorString, mkIOError)
import System.IO.Unsafe (unsafePerformIO)
import System.Posix.Directory (createDirectory)
import System.Posix.Files
  ( FileStatus, getSymbolicLinkStatus, isSymbolicLink, isDirectory, isRegularFile
  , fileSize, setFileMode, fileOwner, fileMode, deviceID, fileID
  , getFileStatus, modificationTimeHiRes )
import System.Posix.Internals (withFilePath)
import System.Posix.IO
  ( fdToHandle, stdInput, stdOutput, openFd, OpenMode(WriteOnly), OpenFileFlags(..), defaultFileFlags )
import System.Posix.User (getEffectiveUserID)
import System.Posix.Unistd (SystemID, getSystemID, nodeName)
import System.Posix.Process (getProcessID)
import System.Posix.Signals
import System.Posix.Signals.Exts (windowChange)
import System.Posix.Terminal
import System.Posix.Types (CSsize(..), Fd(..))
import Text.Read (readMaybe)
import System.IO.Error (isDoesNotExistError)
import System.Process (ProcessHandle, getPid, getProcessExitCode)
import System.Exit (ExitCode)

import Cmedit.TermTypes (PtySignal(..), PathStat(..))

foreign import ccall unsafe "cmedit_get_winsize"
  c_get_winsize :: CInt -> Ptr CInt -> Ptr CInt -> IO CInt

foreign import ccall unsafe "cmedit_get_winsize_px"
  c_get_winsize_px :: CInt -> Ptr CInt -> Ptr CInt -> IO CInt

foreign import ccall safe "cmedit_shm_write"
  c_shm_write :: CString -> Ptr Word8 -> CSize -> IO CInt

foreign import ccall unsafe "cmedit_shm_unlink"
  c_shm_unlink :: CString -> IO CInt

foreign import ccall safe "cmedit_pty_spawn"
  c_pty_spawn
    :: CString -> Ptr CString -> Ptr CString -> CString
    -> CInt -> CInt -> Ptr CInt -> Ptr CInt -> IO CInt

foreign import ccall unsafe "cmedit_pty_read"
  c_pty_read :: CInt -> Ptr Word8 -> CSize -> IO CSsize

foreign import ccall unsafe "cmedit_pty_write"
  c_pty_write :: CInt -> Ptr Word8 -> CSize -> IO CSsize

foreign import ccall unsafe "cmedit_pty_resize"
  c_pty_resize :: CInt -> CInt -> CInt -> CInt -> CInt -> IO CInt

foreign import ccall unsafe "cmedit_pty_foreground"
  c_pty_foreground :: CInt -> IO CInt

foreign import ccall unsafe "cmedit_pty_signal"
  c_pty_signal :: CInt -> CInt -> CInt -> IO CInt

foreign import ccall unsafe "cmedit_killpg"
  c_killpg :: CInt -> CInt -> IO CInt

foreign import ccall unsafe "cmedit_pgid_alive"
  c_pgid_alive :: CInt -> IO CInt

foreign import ccall unsafe "cmedit_pty_reap"
  c_pty_reap :: CInt -> IO CInt

foreign import ccall unsafe "cmedit_close_fd"
  c_close_fd :: CInt -> IO CInt

foreign import ccall unsafe "cmedit_clock_ticks"
  c_clock_ticks :: IO CInt

foreign import ccall safe "cmedit_ctl_listen"
  c_ctl_listen :: CString -> Ptr CInt -> IO CInt

foreign import ccall unsafe "cmedit_ctl_accept"
  c_ctl_accept :: CInt -> Ptr CInt -> IO CInt

foreign import ccall safe "cmedit_ctl_connect"
  c_ctl_connect :: CString -> Ptr CInt -> IO CInt

-- Moves, copies and deletes (plan 0050): all @safe@, see 'RawFile'.
foreign import ccall safe "cmedit_open_read"
  c_open_read :: CString -> IO CInt

foreign import ccall safe "cmedit_open_new"
  c_open_new :: CString -> IO CInt

foreign import ccall safe "read"
  c_read_safe :: CInt -> Ptr Word8 -> CSize -> IO CSsize

foreign import ccall safe "write"
  c_write_safe :: CInt -> Ptr Word8 -> CSize -> IO CSsize

foreign import ccall safe "close"
  c_close_safe :: CInt -> IO CInt

foreign import ccall safe "unlink"
  c_unlink_safe :: CString -> IO CInt

foreign import ccall safe "rmdir"
  c_rmdir_safe :: CString -> IO CInt

foreign import ccall safe "rename"
  c_rename_safe :: CString -> CString -> IO CInt

foreign import ccall safe "cmedit_rename_noreplace"
  c_rename_noreplace :: CString -> CString -> IO CInt

-- | Opaque saved terminal attributes, restored on teardown.
newtype SavedTerm = SavedTerm TerminalAttributes

-- Modes turned off to enter "raw" mode (equivalent to @cfmakeraw@ plus a
-- couple of extras so Ctrl-C/Ctrl-S/Ctrl-Z reach us as bytes rather than
-- signals or flow control).
rawOff :: [TerminalMode]
rawOff =
  [ ProcessInput        -- ICANON: read byte-at-a-time, no line editing
  , EnableEcho          -- ECHO
  , EchoErase, EchoKill, EchoLF
  , KeyboardInterrupts  -- ISIG: deliver ^C/^Z/^\ as bytes
  , ExtendedFunctions   -- IEXTEN
  , StartStopInput      -- IXOFF
  , StartStopOutput     -- IXON: free up ^S/^Q
  , MapCRtoLF           -- ICRNL: keep CR distinct from LF
  , MapLFtoCR, IgnoreCR
  , InterruptOnBreak    -- BRKINT
  , ProcessOutput       -- OPOST: we position everything explicitly
  , CheckParity, StripHighBit, MarkParityErrors
  ]

makeRaw :: TerminalAttributes -> TerminalAttributes
makeRaw a0 =
  let a1 = foldl withoutMode a0 rawOff
      a2 = a1 `withBits` 8
      a3 = a2 `withMinInput` 1
      a4 = a3 `withTime` 0
  in a4

-- | Put the controlling terminal into raw mode, returning the previous
-- attributes so they can be restored later.
setRawMode :: IO SavedTerm
setRawMode = do
  old <- getTerminalAttributes stdInput
  setTerminalAttributes stdInput (makeRaw old) WhenFlushed
  pure (SavedTerm old)

-- | Restore previously-saved terminal attributes.
restoreTermAttrs :: SavedTerm -> IO ()
restoreTermAttrs (SavedTerm old) =
  setTerminalAttributes stdInput old WhenDrained

-- | Run an action with the terminal in raw mode, restoring on the way out.
withRawMode :: IO a -> IO a
withRawMode act = bracket setRawMode restoreTermAttrs (const act)

-- | Is the given handle an interactive terminal?
isTerminal :: Handle -> IO Bool
isTerminal h = hIsTerminalDevice h

-- | Query the terminal size as @(rows, cols)@. Falls back to @$LINES@/
-- @$COLUMNS@ and finally to a conservative 24x80 if the ioctl fails.
getTerminalSize :: IO (Int, Int)
getTerminalSize = do
  r <- tryFd 1
  case r of
    Just sz -> pure sz
    Nothing -> do
      r0 <- tryFd 0
      case r0 of
        Just sz -> pure sz
        Nothing -> do
          r2 <- tryFd 2
          case r2 of
            Just sz -> pure sz
            Nothing -> envFallback
  where
    tryFd :: CInt -> IO (Maybe (Int, Int))
    tryFd fd = alloca $ \pr -> alloca $ \pc -> do
      ok <- c_get_winsize fd pr pc
      if ok == 0
        then do
          rows <- peek pr
          cols <- peek pc
          pure (Just (fromIntegral rows, fromIntegral cols))
        else pure Nothing
    envFallback = do
      ls <- lookupEnv "LINES"
      cs <- lookupEnv "COLUMNS"
      let rows = maybe 24 id (ls >>= readMaybe)
          cols = maybe 80 id (cs >>= readMaybe)
      pure (max 1 rows, max 1 cols)

-- | The terminal's text area in pixels as @(width, height)@, when the kernel
-- knows it (the same @TIOCGWINSZ@ ioctl carries @ws_xpixel@/@ws_ypixel@).
-- Many terminals leave the fields zero — 'Nothing' then, and the driver falls
-- back to the XTWINOPS pixel queries, and past that to a 2:1 cell assumption.
getTerminalPixels :: IO (Maybe (Int, Int))
getTerminalPixels = firstJust [1, 0, 2]
  where
    firstJust [] = pure Nothing
    firstJust (fd : rest) = do
      r <- tryFd fd
      maybe (firstJust rest) (pure . Just) r
    tryFd :: CInt -> IO (Maybe (Int, Int))
    tryFd fd = alloca $ \px -> alloca $ \py -> do
      ok <- c_get_winsize_px fd px py
      if ok == 0
        then do
          x <- peek px
          y <- peek py
          pure (Just (fromIntegral x, fromIntegral y))
        else pure Nothing

-- | Install a SIGWINCH handler that runs the given action on every resize.
installResizeHandler :: IO () -> IO ()
installResizeHandler action =
  void $ installHandler windowChange (Catch action) Nothing

-- | Install handlers for terminating signals so that a controlled shutdown
-- (which restores the terminal) happens instead of an abrupt kill. The
-- handler throws 'UserInterrupt' to the main thread so @bracket@ cleanup runs.
installInterruptHandlers :: ThreadId -> IO ()
installInterruptHandlers tid = do
  let toMain = Catch (throwTo tid UserInterrupt)
  void $ installHandler sigTERM toMain Nothing
  void $ installHandler sigHUP  toMain Nothing

-- | Put stdin/stdout into the binary, unbuffered state the renderer and
-- input parser expect.
configureHandles :: IO ()
configureHandles = do
  hSetBinaryMode stdin True
  hSetBinaryMode stdout True
  hSetBuffering stdin NoBuffering
  hSetBuffering stdout (BlockBuffering Nothing)
  hSetEcho stdin False

-- | What a directory-walk entry is — and, for files, its size. Symbolic
-- links are never followed ('EntryOther'), so tree walks cannot loop.
data EntryStat = EntryDir | EntryFile !Integer | EntryOther

-- | Classify one directory entry. The walkers (workspace search, quick open,
-- go-to-definition) call this once per entry over thousands of files, so it
-- must stay a single @lstat@ on POSIX; 'Nothing' means the entry vanished or
-- can't be stat'd.
statEntry :: FilePath -> IO (Maybe EntryStat)
statEntry path = do
  r <- try (getSymbolicLinkStatus path) :: IO (Either SomeException FileStatus)
  pure $ case r of
    Left _ -> Nothing
    Right st
      | isSymbolicLink st -> Just EntryOther
      | isDirectory st    -> Just EntryDir
      | isRegularFile st  -> Just (EntryFile (toInteger (fileSize st)))
      | otherwise         -> Just EntryOther

-- | What a folder listing needs of one entry (plan 0050, section 4b): is
-- it a folder, its size, when it was last modified. One @stat@, following
-- links (a link to a folder lists as a folder, as 'doesDirectoryExist'
-- says); 'Nothing' when it cannot be had (a dangling link).
listStat :: FilePath -> IO (Maybe (Bool, Integer, UTCTime))
listStat path = do
  r <- try (getFileStatus path) :: IO (Either SomeException FileStatus)
  pure $ case r of
    Left _ -> Nothing
    Right st -> Just ( isDirectory st, toInteger (fileSize st)
                     , posixSecondsToUTCTime (modificationTimeHiRes st) )

-- | A file opened by 'rawOpenRead' or 'rawCreateNew' (a file descriptor).
--
-- __Why not a Handle, "System.Directory" or "System.Posix".__ Their
-- system calls are @unsafe@ foreign calls: GHC's Handles open even regular
-- files @O_NONBLOCK@ and so read, write and close them with unsafe calls,
-- and @unix@ (under @removeFile@, @removeDirectory@, @renamePath@) unlinks,
-- removes and renames with unsafe calls. An unsafe call keeps its
-- capability, so the next garbage collection waits for it, and with it
-- every thread: the event loop, the terminal panel, the input reader. A
-- call that sleeps in the kernel (an unlink waiting for gigabytes under
-- writeback, a write throttled by dirty-page limits, a network file
-- system) froze the whole editor for as long, 20 to 25 s on a slow disk
-- when a large copy was cancelled (plan 0050, "the freeze"). These are
-- @safe@ calls: the caller's thread waits, nothing else does. Background
-- jobs (moves, copies, deletes, transfers) use them for anything that may
-- block on a large file.
newtype RawFile = RawFile CInt

-- | Open a regular file to read. Refuses anything else (a FIFO, a device,
-- a directory: reading one could block or never end) and a final symbolic
-- link, without blocking on either.
rawOpenRead :: FilePath -> IO RawFile
rawOpenRead path = withFilePath path $ \p -> do
  let go = do
        r <- c_open_read p
        if r == -2
          then ioError (ioeSetErrorString (mkIOError InappropriateType "rawOpenRead" Nothing (Just path))
                                          "not a regular file")
        else if r == -1
          then do e <- getErrno
                  if e == eINTR then go else throwErrnoPath "rawOpenRead" path
        else pure (RawFile r)
  go

-- | Create a new file to write: fails if anything (a symbolic link
-- included) has the name already, and never truncates. Mode 0666 less the
-- umask.
rawCreateNew :: FilePath -> IO RawFile
rawCreateNew path = withFilePath path $ \p -> do
  let go = do
        r <- c_open_new p
        if r == -1
          then do e <- getErrno
                  if e == eINTR then go else throwErrnoPath "rawCreateNew" path
          else pure (RawFile r)
  go

-- | Read at most @n@ bytes; empty at the end of the file.
rawRead :: RawFile -> Int -> IO BS.ByteString
rawRead (RawFile fd) n =
  BSI.createAndTrim (max 0 n) $ \buf ->
    fromIntegral <$> throwErrnoIfMinus1Retry "rawRead" (c_read_safe fd buf (fromIntegral (max 0 n)))

-- | Write all of the bytes.
rawWrite :: RawFile -> BS.ByteString -> IO ()
rawWrite (RawFile fd) bs = BU.unsafeUseAsCStringLen bs $ \(p, len) -> go (castPtr p) len
  where
    go :: Ptr Word8 -> Int -> IO ()
    go _ 0 = pure ()
    go p k = do
      w <- fromIntegral <$> throwErrnoIfMinus1Retry "rawWrite" (c_write_safe fd p (fromIntegral k))
      if w <= 0 then ioError (userError "rawWrite: no progress") else go (p `plusPtr` w) (k - w)

-- | Close the file. An error here can be a write that failed late (a full
-- disk, a network file system), so a file being written must check it.
rawClose :: RawFile -> IO ()
rawClose (RawFile fd) = do
  r <- c_close_safe fd
  when (r == -1) $ do
    e <- getErrno
    -- (Linux closes the descriptor even then; retrying could close another)
    unless (e == eINTR) (throwErrno "rawClose")

-- | Delete a file or a symbolic link (never what it points to).
removeFileSafe :: FilePath -> IO ()
removeFileSafe path = withFilePath path $ \p ->
  retryPath_ "removeFile" path (c_unlink_safe p)

-- | Delete an empty folder.
removeDirSafe :: FilePath -> IO ()
removeDirSafe path = withFilePath path $ \p ->
  retryPath_ "removeDirectory" path (c_rmdir_safe p)

-- | Rename a file or folder, as @rename(2)@ (and 'System.Directory.renamePath'):
-- a file at the new name is replaced; across file systems it fails with
-- an 'UnsupportedOperation' error (EXDEV).
renamePathSafe :: FilePath -> FilePath -> IO ()
renamePathSafe from to = withFilePath from $ \f -> withFilePath to $ \t ->
  retryPath_ "renamePath" from (c_rename_safe f t)

-- | Rename a file or folder, never replacing: a taken new name fails with
-- an 'AlreadyExists' error (atomically where the kernel can:
-- @renameat2(RENAME_NOREPLACE)@ on Linux, @renamex_np(RENAME_EXCL)@ on
-- macOS; elsewhere an @lstat@ then @rename@). Across file systems it fails
-- with an 'UnsupportedOperation' error (EXDEV).
renameNoReplaceSafe :: FilePath -> FilePath -> IO ()
renameNoReplaceSafe from to = withFilePath from $ \f -> withFilePath to $ \t ->
  retryPath_ "renamePath" to (c_rename_noreplace f t)

-- | Which file a path names, not following a final symbolic link (device
-- and inode here; volume serial and file index on Windows): two paths with
-- the same identity are the same file (a hard link, or one name seen
-- through a case-insensitive file system).
data FileIdentity = FileIdentity !Integer !Integer
  deriving (Eq, Show)

-- | 'Nothing' when nothing is at the path; any other failure is thrown.
pathIdentity :: FilePath -> IO (Maybe FileIdentity)
pathIdentity path = do
  r <- try (getSymbolicLinkStatus path)
  case r of
    Right st -> pure (Just (FileIdentity (toInteger (deviceID st)) (toInteger (fileID st))))
    Left e | isDoesNotExistError e -> pure Nothing
           | otherwise -> ioError e

-- | Stop a child started with @create_group = True@ and everything it
-- started: SIGTERM to its process group, a short grace (at most
-- 'killGraceUs') for it to go, then SIGKILL to the group.
killProcessTree :: ProcessHandle -> IO ()
killProcessTree ph = do
  mpid <- getPid ph
  case mpid of
    Nothing -> pure ()      -- already reaped: its group went with it or was never ours
    Just pid -> do
      _ <- try (signalProcessGroup sigTERM pid) :: IO (Either SomeException ())
      let waitGone n = do
            done <- either (const True) isJust <$> (try (getProcessExitCode ph) :: IO (Either SomeException (Maybe ExitCode)))
            if done || n <= (0 :: Int) then pure () else threadDelay 20000 >> waitGone (n - 1)
      waitGone (killGraceUs `div` 20000)
      _ <- try (signalProcessGroup sigKILL pid) :: IO (Either SomeException ())
      pure ()

killGraceUs :: Int
killGraceUs = 300000

-- A call returning -1 with errno: retried on EINTR, else an error naming
-- the path.
retryPath_ :: String -> FilePath -> IO CInt -> IO ()
retryPath_ loc path act = do
  r <- act
  when (r == -1) $ do
    e <- getErrno
    if e == eINTR then retryPath_ loc path act else throwErrnoPath loc path

-- | Restrict a path to its owner (@0700@ / @rwx------@).
--
-- The crash-recovery journal directory holds the /content/ of whatever was
-- being edited, so it must not be world-readable in a shared @~\/.cache@ or
-- under a permissive umask. Best-effort: a failure here is not a reason to
-- refuse to journal, and the Windows twin has no mode bits to set at all
-- (the profile directory is already per-user there).
setPrivateMode :: FilePath -> IO ()
setPrivateMode path = do
  r <- try (setFileMode path 0o700) :: IO (Either SomeException ())
  pure (either (const ()) id r)

-- | Restrict a file to its owner, read and write (@0600@): the terminal
-- panel's shell-integration scripts. Best-effort like 'setPrivateMode'.
setPrivateFileMode :: FilePath -> IO ()
setPrivateFileMode path = do
  r <- try (setFileMode path 0o600) :: IO (Either SomeException ())
  pure (either (const ()) id r)

-- | What @lstat@ says about a path (a symlink is reported as one, never
-- followed); 'Nothing' when there is nothing there or it cannot be read.
pathStat :: FilePath -> IO (Maybe PathStat)
pathStat path = do
  r <- try (getSymbolicLinkStatus path) :: IO (Either SomeException FileStatus)
  pure $ case r of
    Left _ -> Nothing
    Right st -> Just PathStat
      { pstDir = isDirectory st && not (isSymbolicLink st)
      , pstLink = isSymbolicLink st
      , pstOwner = fromIntegral (fileOwner st)
      , pstMode = fromIntegral (fileMode st) .&. 0o7777 }

-- | The effective user id.
currentUid :: IO Int
currentUid = fromIntegral <$> getEffectiveUserID

-- | This machine's name (uname's nodename), or "" when it cannot be had.
hostName :: IO String
hostName = either (const "") nodeName <$> (try getSystemID :: IO (Either SomeException SystemID))

-- | @mkdir(path, 0700)@: a new directory only, made in one step with its
-- owner's mode (an existing name is a 'Left', never reused), then set to
-- exactly @0700@ in case the umask took the owner's bits. The caller makes
-- it only inside a directory nobody else can write to, and checks it with
-- 'pathStat' afterwards.
mkdirPrivate :: FilePath -> IO (Either String ())
mkdirPrivate path = do
  r <- try (createDirectory path 0o700 >> setFileMode path 0o700) :: IO (Either SomeException ())
  pure (either (Left . show) Right r)

-- | Write a new file, mode @0600@: @O_CREAT | O_EXCL | O_NOFOLLOW@, so an
-- existing name (a symlink planted there included) is a 'Left' and nothing
-- is written through it.
writeNewPrivate :: FilePath -> BS.ByteString -> IO (Either String ())
writeNewPrivate path bytes = do
  r <- try (do fd <- openFd path WriteOnly defaultFileFlags
                       { creat = Just 0o600, exclusive = True, nofollow = True, cloexec = True }
               h <- fdToHandle fd
               (hSetBinaryMode h True >> BS.hPut h bytes) `finally` hClose h) :: IO (Either SomeException ())
  pure (either (Left . show) Right r)

------------------------------------------------------------------------------
-- Local graphics transfer (kitty t=s POSIX shared memory)

-- | Medium used by 'writeKittyLocal': POSIX shared memory (@t=s@) or an
-- auto-deleted temporary file (@t=t@).
data KittyLocalKind = KittyLocalShm | KittyLocalTemp
  deriving (Eq, Show)

{-# NOINLINE shmCounterRef #-}
shmCounterRef :: IORef Int
shmCounterRef = unsafePerformIO (newIORef 0)

{-# NOINLINE shmTagStr #-}
shmTagStr :: String
shmTagStr = unsafePerformIO $ do
  ns <- getMonotonicTimeNSec
  let tag = (ns `shiftR` 4) .&. 0xFFFFFFFF
  pure (showHex tag "")

-- | Write raw pixel bytes into a fresh one-shot POSIX shared-memory object
-- (mode @0600@, @O_CREAT | O_EXCL@) and return @(KittyLocalShm, name)@ for
-- kitty @t=s@ transport. The name stays under 30 characters so it satisfies
-- macOS's 31-byte @PSHMNAMLEN@ limit as well as Linux. Returns 'Nothing' on
-- any error (full @/dev/shm@, permissions, etc.) so the caller falls back to
-- inline @t=d@.
writeKittyLocal :: BS.ByteString -> IO (Maybe (KittyLocalKind, String))
writeKittyLocal bs = do
  pid <- getProcessID
  attempt pid (4 :: Int)
  where
    attempt _ 0 = pure Nothing
    attempt pid tries = do
      seqNo <- atomicModifyIORef' shmCounterRef (\n -> let !n' = n + 1 in (n', n'))
      let name = "/cm-" ++ show pid ++ "-" ++ shmTagStr ++ "-" ++ show (seqNo `mod` 1000000)
      rc <- withCString name $ \cname ->
              BU.unsafeUseAsCStringLen bs $ \(ptr, len) ->
                c_shm_write cname (castPtr ptr) (fromIntegral len)
      case rc of
        0 -> pure (Just (KittyLocalShm, name))
        1 -> attempt pid (tries - 1)   -- EEXIST: retry with next sequence number
        _ -> pure Nothing

-- | Best-effort cleanup for a transfer object created by 'writeKittyLocal'.
-- @ENOENT@ is normal once the terminal has already consumed and unlinked the object.
unlinkKittyLocal :: KittyLocalKind -> String -> IO ()
unlinkKittyLocal KittyLocalShm name =
  void (withCString name c_shm_unlink)
unlinkKittyLocal KittyLocalTemp path =
  void (try (removeFile path) :: IO (Either SomeException ()))

------------------------------------------------------------------------------
-- Pseudo-terminal

-- | An active pseudo-terminal: master file descriptor, child PID, cached
-- reap status, and a close lock so teardown is idempotent and race-free.
data Pty = Pty
  { ptyFdVar     :: !(MVar (Maybe Fd))
  , ptyChildPid  :: !Int
  , ptyExitVar   :: !(MVar (Maybe Int))
  , ptyCloseLock :: !(MVar ())
  }

ptySupported :: Bool
ptySupported = True

ptyReadBufSize :: Int
ptyReadBufSize = 65536

formatErrno :: String -> CInt -> String
formatErrno loc err = show (errnoToIOError loc (Errno err) Nothing Nothing)

sigToCInt :: PtySignal -> CInt
sigToCInt = \case
  PSInt  -> 0
  PSQuit -> 1
  PSTerm -> 2
  PSKill -> 3
  PSStop -> 4
  PSCont -> 5
  PSHup  -> 6

-- | Spawn @prog@ with @args@, the complete environment @env@, working
-- directory @cwd@, and initial window size @(rows, cols)@ inside a new
-- pseudo-terminal.
ptySpawn
  :: FilePath -> [String] -> [(String, String)] -> FilePath -> (Int, Int)
  -> IO (Either String Pty)
ptySpawn prog args env cwd (rows, cols) = do
  mexe <- findExecutable prog
  case mexe of
    Nothing -> pure (Left ("ptySpawn: executable not found: " ++ prog))
    Just resolved -> do
      let argvList = prog : args
          envList  = [k ++ "=" ++ v | (k, v) <- env]
      withCString resolved $ \cprog ->
        withCString cwd $ \ccwd ->
          withMany withCString argvList $ \cargv ->
            withArray0 nullPtr cargv $ \argvPtr ->
              withMany withCString envList $ \cenv ->
                withArray0 nullPtr cenv $ \envPtr ->
                  alloca $ \pMaster ->
                    alloca $ \pPid -> do
                      rc <- c_pty_spawn cprog argvPtr envPtr ccwd
                              (fromIntegral rows) (fromIntegral cols)
                              pMaster pPid
                      if rc /= 0
                        then pure (Left (formatErrno "ptySpawn" rc))
                        else do
                          mfd <- peek pMaster
                          pid <- peek pPid
                          fdVar <- newMVar (Just (Fd mfd))
                          exVar <- newMVar Nothing
                          cLock <- newMVar ()
                          pure (Right Pty
                            { ptyFdVar     = fdVar
                            , ptyChildPid  = fromIntegral pid
                            , ptyExitVar   = exVar
                            , ptyCloseLock = cLock
                            })

-- | Read up to 64 KiB from the PTY master. Blocks only the calling Haskell
-- thread via 'threadWaitRead'. Returns an empty 'BS.ByteString' on EOF.
-- Every returned chunk is copied into a fresh exact-size 'BS.ByteString'.
ptyRead :: Pty -> IO BS.ByteString
ptyRead p = go
  where
    go = do
      mfd <- readMVar (ptyFdVar p)
      case mfd of
        Nothing -> pure BS.empty
        Just fd -> do
          waited <- try (threadWaitRead fd) :: IO (Either IOError ())
          case waited of
            Left _ -> pure BS.empty
            Right () -> do
              res <- withMVar (ptyFdVar p) $ \case
                Nothing -> pure (Right BS.empty)
                Just (Fd cfd) -> allocaBytes ptyReadBufSize $ \buf -> do
                  n <- c_pty_read cfd buf (fromIntegral ptyReadBufSize)
                  if | n > 0     -> Right <$> BS.packCStringLen (castPtr buf, fromIntegral n)
                     | n == (-2) -> pure (Left ())
                     | otherwise -> pure (Right BS.empty)
              case res of
                Left ()  -> go
                Right bs -> pure bs

data WriteStep = WriteStop | WriteAdv !Int | WriteWait !Fd

-- | Write all bytes of @bs@ to the PTY master without blocking the RTS.
ptyWrite :: Pty -> BS.ByteString -> IO ()
ptyWrite p bs
  | BS.null bs = pure ()
  | otherwise  = go 0
  where
    total = BS.length bs
    go !off
      | off >= total = pure ()
      | otherwise = do
          step <- withMVar (ptyFdVar p) $ \case
            Nothing -> pure WriteStop
            Just fd@(Fd cfd) -> BU.unsafeUseAsCStringLen bs $ \(ptr, _) -> do
              let !remLen = total - off
              n <- c_pty_write cfd (castPtr ptr `plusPtr` off) (fromIntegral remLen)
              pure $ if | n > 0     -> WriteAdv (fromIntegral n)
                        | n == (-2) -> WriteWait fd
                        | otherwise -> WriteStop
          case step of
            WriteStop    -> pure ()
            WriteAdv k   -> go (off + k)
            WriteWait fd -> do
              waited <- try (threadWaitWrite fd) :: IO (Either IOError ())
              case waited of
                Left _   -> pure ()
                Right () -> go off

-- | Update the PTY window size (@TIOCSWINSZ@): (rows, cols) and the same
-- in pixels ((0, 0) when unknown), sending SIGWINCH to the foreground
-- process group.
ptyResize :: Pty -> (Int, Int) -> (Int, Int) -> IO ()
ptyResize p (rows, cols) (xpx, ypx) = withMVar (ptyFdVar p) $ \case
  Nothing       -> pure ()
  Just (Fd cfd) -> void (c_pty_resize cfd (fromIntegral rows) (fromIntegral cols)
                                          (fromIntegral xpx) (fromIntegral ypx))

-- | PID of the shell (session leader) spawned inside the PTY.
ptyPid :: Pty -> Int
ptyPid = ptyChildPid

-- | Foreground process group ID (@tcgetpgrp@ on the master), if available.
ptyForeground :: Pty -> IO (Maybe Int)
ptyForeground p = withMVar (ptyFdVar p) $ \case
  Nothing -> pure Nothing
  Just (Fd cfd) -> do
    pg <- c_pty_foreground cfd
    pure $ if pg > 0 then Just (fromIntegral pg) else Nothing

-- | Deliver a signal to the foreground process group, falling back to the
-- child PID. No-op once the child has already been reaped.
ptySignal :: Pty -> PtySignal -> IO ()
ptySignal p sig = do
  reaped <- isJust <$> readMVar (ptyExitVar p)
  unless reaped $ do
    mfg <- ptyForeground p
    let pg = maybe (-1) id mfg
    void (c_pty_signal (fromIntegral pg) (fromIntegral (ptyChildPid p)) (sigToCInt sig))

-- | Deliver a signal directly to process group @pgid@ (no fallback to the
-- shell). Returns 'True' when the signal was delivered.
ptySignalGroup :: Int -> PtySignal -> IO Bool
ptySignalGroup pgid sig
  | pgid <= 0 = pure False
  | otherwise = (== 0) <$> c_killpg (fromIntegral pgid) (sigToCInt sig)

-- | Does process group @pgid@ still exist?
ptyGroupAlive :: Int -> IO Bool
ptyGroupAlive pgid
  | pgid <= 0 = pure False
  | otherwise = (/= 0) <$> c_pgid_alive (fromIntegral pgid)

-- | Non-blocking reap (@waitpid(WNOHANG)@). Returns @Just status@ once the
-- child has exited (@128 + sig@ when killed by signal). Safe to call
-- repeatedly: the result is cached once the child is reaped.
ptyReap :: Pty -> IO (Maybe Int)
ptyReap p = modifyMVar (ptyExitVar p) $ \case
  cached@(Just _) -> pure (cached, cached)
  Nothing -> do
    rc <- c_pty_reap (fromIntegral (ptyChildPid p))
    if rc >= 0
      then let !st = Just (fromIntegral rc) in pure (st, st)
      else pure (Nothing, Nothing)

-- | Tear down the PTY: send SIGHUP to the foreground group and the child's
-- process group, close the master fd, and reap the child (escalating to
-- SIGKILL after 0.5 s if still alive). Idempotent.
ptyClose :: Pty -> IO ()
ptyClose p = withMVar (ptyCloseLock p) $ \_ -> do
  mfg <- ptyForeground p
  alreadyReaped <- isJust <$> readMVar (ptyExitVar p)
  unless alreadyReaped $ do
    let sendGroup sig = do
          case mfg of
            Just fg | fg > 0 && fg /= ptyChildPid p ->
              void (c_killpg (fromIntegral fg) (sigToCInt sig))
            _ -> pure ()
          void (c_killpg (fromIntegral (ptyChildPid p)) (sigToCInt sig))
    sendGroup PSHup
    sendGroup PSCont
  mfd <- modifyMVar (ptyFdVar p) $ \cur -> pure (Nothing, cur)
  case mfd of
    Nothing -> pure ()
    Just fd -> closeFdWith (\(Fd cfd) -> void (c_close_fd cfd)) fd
  unless alreadyReaped $ do
    r0 <- ptyReap p
    case r0 of
      Just _  -> pure ()
      Nothing -> do
        r1 <- waitReap 50
        case r1 of
          Just _  -> pure ()
          Nothing -> do
            case mfg of
              Just fg | fg > 0 && fg /= ptyChildPid p ->
                void (c_killpg (fromIntegral fg) (sigToCInt PSKill))
              _ -> pure ()
            void (c_killpg (fromIntegral (ptyChildPid p)) (sigToCInt PSKill))
            void (waitReap 50)
  where
    waitReap :: Int -> IO (Maybe Int)
    waitReap 0 = ptyReap p
    waitReap n = do
      threadDelay 10000
      r <- ptyReap p
      case r of
        Just _  -> pure r
        Nothing -> waitReap (n - 1)

-- | System clock ticks per second (@sysconf(_SC_CLK_TCK)@).
{-# NOINLINE procClockTicks #-}
procClockTicks :: Int
procClockTicks = unsafePerformIO (fromIntegral <$> c_clock_ticks)

------------------------------------------------------------------------------
-- Control socket (AF_UNIX, SOCK_STREAM)

data CtlServer = CtlServer
  { ctlFdVar :: !(MVar (Maybe Fd))
  , ctlPath  :: !FilePath
  }

-- | Listen on a Unix domain stream socket at @path@ (mode @0600@; caller
-- ensures the parent directory is @0700@). Removes a stale socket file first
-- only if @connect()@ to it fails.
ctlListen :: FilePath -> IO (Either String CtlServer)
ctlListen path =
  withCString path $ \cpath ->
    alloca $ \perr -> do
      fd <- c_ctl_listen cpath perr
      if fd < 0
        then do
          err <- peek perr
          pure (Left (formatErrno "ctlListen" err))
        else do
          fdVar <- newMVar (Just (Fd fd))
          pure (Right (CtlServer fdVar path))

-- | Accept one client connection on @srv@, returning a binary-mode 'Handle'.
-- Blocks only the calling Haskell thread via 'threadWaitRead'.
ctlAccept :: CtlServer -> IO Handle
ctlAccept srv = go
  where
    go = do
      mfd <- readMVar (ctlFdVar srv)
      case mfd of
        Nothing -> ioError (mkIOError eofErrorType "ctlAccept: server closed" Nothing (Just (ctlPath srv)))
        Just fd -> do
          threadWaitRead fd
          res <- withMVar (ctlFdVar srv) $ \case
            Nothing -> pure (Left (-3))
            Just (Fd lfd) -> alloca $ \perr -> do
              cfd <- c_ctl_accept lfd perr
              if cfd >= 0
                then pure (Right cfd)
                else if cfd == (-2)
                  then pure (Left (-2))
                  else do
                    err <- peek perr
                    pure (Left err)
          case res of
            Left (-3) -> ioError (mkIOError eofErrorType "ctlAccept: server closed" Nothing (Just (ctlPath srv)))
            Left (-2) -> go
            Left err  -> ioError (errnoToIOError "ctlAccept" (Errno err) Nothing (Just (ctlPath srv)))
            Right cfd -> do
              h <- fdToHandle (Fd cfd)
              hSetBinaryMode h True
              hSetBuffering h NoBuffering
              pure h

-- | Close the listening socket and unlink its socket file. Idempotent.
ctlCloseServer :: CtlServer -> IO ()
ctlCloseServer srv = do
  mfd <- modifyMVar (ctlFdVar srv) $ \cur -> pure (Nothing, cur)
  case mfd of
    Nothing -> pure ()
    Just fd -> do
      closeFdWith (\(Fd cfd) -> void (c_close_fd cfd)) fd
      void (try (removeFile (ctlPath srv)) :: IO (Either SomeException ()))

-- | Connect to a control socket at @path@, returning a binary-mode 'Handle'.
ctlConnect :: FilePath -> IO (Either String Handle)
ctlConnect path =
  withCString path $ \cpath ->
    alloca $ \perr -> do
      cfd <- c_ctl_connect cpath perr
      if cfd < 0
        then do
          err <- peek perr
          pure (Left (formatErrno "ctlConnect" err))
        else do
          r <- try $ do
            h <- fdToHandle (Fd cfd)
            hSetBinaryMode h True
            hSetBuffering h NoBuffering
            pure h
          case (r :: Either SomeException Handle) of
            Left e  -> do
              void (c_close_fd cfd)
              pure (Left (show e))
            Right h -> pure (Right h)
