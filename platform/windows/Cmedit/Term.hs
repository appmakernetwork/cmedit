{-# LANGUAGE ForeignFunctionInterface #-}
-- | The Windows platform layer: the twin of @platform/posix/Cmedit/Term.hs@
-- with the identical export list; the build picks one. Raw mode is the
-- console API's virtual-terminal mode — @SetConsoleMode@ with
-- ENABLE_VIRTUAL_TERMINAL_INPUT / ENABLE_VIRTUAL_TERMINAL_PROCESSING — so
-- keystrokes, mouse reports and our output travel as the same VT escape
-- sequences the rest of the editor already speaks. Everything here is
-- hand-rolled kernel32 FFI (in the spirit of the project, and so the build
-- needs no @Win32@ package). Requires a VT-capable console: Windows 10
-- 1809+ (Windows Terminal recommended; it is the Windows 11 default).
--
-- There is no SIGWINCH on Windows, so resize is a 200 ms poll of the console
-- geometry; console close/logoff/shutdown arrive via @SetConsoleCtrlHandler@
-- and are converted to the same 'UserInterrupt' the POSIX side uses, so the
-- driver's bracketed teardown still runs.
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

import Control.Concurrent (ThreadId, forkIO, threadDelay)
import Control.Exception (SomeAsyncException(..), SomeException, bracket, fromException, handle, onException, throwIO, throwTo, try, AsyncException(UserInterrupt))
import Control.Monad (void, when)
import Data.Bits ((.&.), (.|.), complement)
import qualified Data.ByteString as BS
import Data.Int (Int16)
import Data.Word (Word8, Word32)
import qualified Data.ByteString.Internal as BSI
import qualified Data.ByteString.Unsafe as BU
import Data.Char (isAlpha)
import Data.List (isPrefixOf)
import Foreign.C.String (CWString, withCWString, peekCWStringLen)
import Foreign.Marshal.Array (allocaArray)
import Foreign.C.Types (CInt(..))
import Foreign.Marshal.Alloc (alloca, allocaBytes)
import Foreign.Ptr (FunPtr, Ptr, castPtr, nullPtr, plusPtr)
import Foreign.Storable (peek, peekByteOff)
import GHC.IO.Exception (IOException(..), IOErrorType(..))
import System.Directory (doesDirectoryExist, doesFileExist, getFileSize, getModificationTime, getTemporaryDirectory, pathIsSymbolicLink, removeFile)
import Data.Time.Clock (UTCTime)
import System.Environment (lookupEnv)
import System.IO
import Text.Read (readMaybe)
import System.Process (ProcessHandle, terminateProcess)

import Cmedit.TermTypes (PtySignal, PathStat)

type HANDLE = Ptr ()
type DWORD  = Word32

foreign import ccall unsafe "GetStdHandle"
  c_GetStdHandle :: DWORD -> IO HANDLE
foreign import ccall unsafe "GetConsoleMode"
  c_GetConsoleMode :: HANDLE -> Ptr DWORD -> IO CInt
foreign import ccall unsafe "SetConsoleMode"
  c_SetConsoleMode :: HANDLE -> DWORD -> IO CInt
foreign import ccall unsafe "GetConsoleScreenBufferInfo"
  c_GetConsoleScreenBufferInfo :: HANDLE -> Ptr () -> IO CInt
foreign import ccall unsafe "GetConsoleCP"
  c_GetConsoleCP :: IO DWORD
foreign import ccall unsafe "GetConsoleOutputCP"
  c_GetConsoleOutputCP :: IO DWORD
foreign import ccall unsafe "SetConsoleCP"
  c_SetConsoleCP :: DWORD -> IO CInt
foreign import ccall unsafe "SetConsoleOutputCP"
  c_SetConsoleOutputCP :: DWORD -> IO CInt

-- Moves, copies and deletes (plan 0050): all @safe@, see 'RawFile'.
foreign import ccall safe "CreateFileW"
  c_CreateFileW :: CWString -> DWORD -> DWORD -> Ptr () -> DWORD -> DWORD -> HANDLE -> IO HANDLE
foreign import ccall safe "ReadFile"
  c_ReadFile :: HANDLE -> Ptr Word8 -> DWORD -> Ptr DWORD -> Ptr () -> IO CInt
foreign import ccall safe "WriteFile"
  c_WriteFile :: HANDLE -> Ptr Word8 -> DWORD -> Ptr DWORD -> Ptr () -> IO CInt
foreign import ccall safe "CloseHandle"
  c_CloseHandle :: HANDLE -> IO CInt
foreign import ccall safe "GetFileType"
  c_GetFileType :: HANDLE -> IO DWORD
foreign import ccall safe "DeleteFileW"
  c_DeleteFileW :: CWString -> IO CInt
foreign import ccall safe "RemoveDirectoryW"
  c_RemoveDirectoryW :: CWString -> IO CInt
foreign import ccall safe "MoveFileExW"
  c_MoveFileExW :: CWString -> CWString -> DWORD -> IO CInt
foreign import ccall unsafe "GetFullPathNameW"
  c_GetFullPathNameW :: CWString -> DWORD -> CWString -> Ptr CWString -> IO DWORD
foreign import ccall safe "GetFileInformationByHandle"
  c_GetFileInformationByHandle :: HANDLE -> Ptr Word8 -> IO CInt
foreign import ccall safe "GetFileAttributesW"
  c_GetFileAttributesW :: CWString -> IO DWORD
-- (the RTS keeps a thread's last error across its own switches)
foreign import ccall unsafe "GetLastError"
  c_GetLastError :: IO DWORD

-- The console ctrl-event callback runs on an OS thread of the system's
-- choosing; the threaded RTS (which the build always uses) handles that.
type CtrlHandler = DWORD -> IO CInt
foreign import ccall "wrapper"
  mkCtrlHandler :: CtrlHandler -> IO (FunPtr CtrlHandler)
foreign import ccall unsafe "SetConsoleCtrlHandler"
  c_SetConsoleCtrlHandler :: FunPtr CtrlHandler -> CInt -> IO CInt

stdInputHandle, stdOutputHandle :: DWORD
stdInputHandle  = 0xFFFFFFF6  -- STD_INPUT_HANDLE  (-10)
stdOutputHandle = 0xFFFFFFF5  -- STD_OUTPUT_HANDLE (-11)

-- Input-mode flags.
eProcessedInput, eLineInput, eEchoInput, eMouseInput, eQuickEdit,
  eExtendedFlags, eVtInput :: DWORD
eProcessedInput = 0x0001   -- ^C as an event, not a byte — off in raw mode
eLineInput      = 0x0002   -- cooked line editing (ICANON's cousin)
eEchoInput      = 0x0004
eMouseInput     = 0x0010   -- INPUT_RECORD mouse events; we take mouse via VT instead
eQuickEdit      = 0x0040   -- click-to-select would swallow the mouse
eExtendedFlags  = 0x0080   -- required for eQuickEdit to be honoured
eVtInput        = 0x0200   -- ENABLE_VIRTUAL_TERMINAL_INPUT: keys arrive as VT bytes

-- Output-mode flags.
eProcessedOutput, eVtProcessing, eNoAutoReturn :: DWORD
eProcessedOutput = 0x0001
eVtProcessing    = 0x0004  -- ENABLE_VIRTUAL_TERMINAL_PROCESSING: interpret our escapes
eNoAutoReturn    = 0x0008  -- DISABLE_NEWLINE_AUTO_RETURN: we position explicitly

utf8CodePage :: DWORD
utf8CodePage = 65001

-- | Saved console modes and code pages, restored on teardown. A 'Nothing'
-- mode means the handle wasn't a console (e.g. redirected) and is left alone.
-- Fields, in order: input mode, output mode, input code page, output code
-- page. Only ever built and taken apart positionally, so no selectors.
data SavedTerm = SavedTerm !(Maybe DWORD) !(Maybe DWORD) !DWORD !DWORD

getMode :: HANDLE -> IO (Maybe DWORD)
getMode h = allocaBytes 4 $ \p -> do
  ok <- c_GetConsoleMode h p
  if ok == 0 then pure Nothing else Just <$> peekByteOff p 0

-- | Put the console into raw VT mode, returning the previous state so it can
-- be restored later.
setRawMode :: IO SavedTerm
setRawMode = do
  hin  <- c_GetStdHandle stdInputHandle
  hout <- c_GetStdHandle stdOutputHandle
  mIn  <- getMode hin
  mOut <- getMode hout
  inCP  <- c_GetConsoleCP
  outCP <- c_GetConsoleOutputCP
  case mIn of
    Nothing -> pure ()
    Just m  -> void $ c_SetConsoleMode hin $
      (m .&. complement (eProcessedInput .|. eLineInput .|. eEchoInput
                         .|. eMouseInput .|. eQuickEdit))
        .|. eExtendedFlags .|. eVtInput
  case mOut of
    Nothing -> pure ()
    Just m  -> void $ c_SetConsoleMode hout $
      m .|. eProcessedOutput .|. eVtProcessing .|. eNoAutoReturn
  void $ c_SetConsoleCP utf8CodePage
  void $ c_SetConsoleOutputCP utf8CodePage
  pure (SavedTerm mIn mOut inCP outCP)

-- | Restore previously-saved console modes and code pages.
restoreTermAttrs :: SavedTerm -> IO ()
restoreTermAttrs (SavedTerm mIn mOut inCP outCP) = do
  hin  <- c_GetStdHandle stdInputHandle
  hout <- c_GetStdHandle stdOutputHandle
  maybe (pure ()) (void . c_SetConsoleMode hin)  mIn
  maybe (pure ()) (void . c_SetConsoleMode hout) mOut
  void $ c_SetConsoleCP inCP
  void $ c_SetConsoleOutputCP outCP

-- | Run an action with the console in raw mode, restoring on the way out.
withRawMode :: IO a -> IO a
withRawMode act = bracket setRawMode restoreTermAttrs (const act)

-- | Is the given handle an interactive terminal?
isTerminal :: Handle -> IO Bool
isTerminal h = hIsTerminalDevice h

-- | Query the console size as @(rows, cols)@ from the visible window
-- rectangle (the screen buffer can be much taller than the window). Falls
-- back to @$LINES@/@$COLUMNS@ and finally to a conservative 24x80.
getTerminalSize :: IO (Int, Int)
getTerminalSize = do
  h <- c_GetStdHandle stdOutputHandle
  r <- windowRect h
  case r of
    Just sz -> pure sz
    Nothing -> envFallback
  where
    envFallback = do
      ls <- lookupEnv "LINES"
      cs <- lookupEnv "COLUMNS"
      let rows = maybe 24 id (ls >>= readMaybe)
          cols = maybe 80 id (cs >>= readMaybe)
      pure (max 1 rows, max 1 cols)

-- CONSOLE_SCREEN_BUFFER_INFO is 22 bytes; srWindow (a SMALL_RECT of four
-- SHORTs: Left, Top, Right, Bottom) sits at byte offset 10.
windowRect :: HANDLE -> IO (Maybe (Int, Int))
windowRect h = allocaBytes 24 $ \p -> do
  ok <- c_GetConsoleScreenBufferInfo h p
  if ok == 0
    then pure Nothing
    else do
      left   <- peekByteOff p 10 :: IO Int16
      top    <- peekByteOff p 12 :: IO Int16
      right  <- peekByteOff p 14 :: IO Int16
      bottom <- peekByteOff p 16 :: IO Int16
      let rows = fromIntegral bottom - fromIntegral top  + 1
          cols = fromIntegral right  - fromIntegral left + 1
      pure $ if rows <= 0 || cols <= 0 then Nothing else Just (rows, cols)

-- | The console knows nothing about pixels. 'Nothing' here means the driver
-- falls back to the XTWINOPS pixel queries (which Windows Terminal answers),
-- and past that to the 2:1 cell assumption.
getTerminalPixels :: IO (Maybe (Int, Int))
getTerminalPixels = pure Nothing

-- | There is no SIGWINCH: poll the window rectangle and run the action when
-- it moves. 200 ms keeps a drag-resize feeling live at negligible cost (the
-- query is one memory read from the console server).
installResizeHandler :: IO () -> IO ()
installResizeHandler action = void $ forkIO $ do
  sz0 <- getTerminalSize
  let loop prev = do
        threadDelay 200000
        sz <- getTerminalSize
        if sz /= prev then action >> loop sz else loop prev
  loop sz0

-- | Convert console close/logoff/shutdown events into the same
-- 'UserInterrupt' the POSIX signal handlers throw, so the driver's bracketed
-- teardown (restore modes, leave the alt screen) runs before the process
-- dies. The short sleep keeps the handler alive while the main thread
-- unwinds — Windows terminates the process once the handler returns.
installInterruptHandlers :: ThreadId -> IO ()
installInterruptHandlers tid = do
  cb <- mkCtrlHandler $ \ev ->
    if ev == 2 || ev == 5 || ev == 6   -- CTRL_CLOSE / CTRL_LOGOFF / CTRL_SHUTDOWN
      then do
        throwTo tid UserInterrupt
        threadDelay 500000
        pure 1
      else pure 1  -- ^C/^Break arrive as input bytes in raw mode; never kill us
  -- The FunPtr is deliberately never freed: the console owns it for the
  -- lifetime of the process.
  void $ c_SetConsoleCtrlHandler cb 1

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
-- links (and junctions) are never followed ('EntryOther'), so tree walks
-- cannot loop.
data EntryStat = EntryDir | EntryFile !Integer | EntryOther

-- | Classify one directory entry. POSIX does this in a single @lstat@; here
-- it is a few queries against the directory package, which is fine — the
-- walkers are pooled background threads and NTFS metadata is cached.
-- 'Nothing' means the entry vanished or can't be stat'd.
-- | What a folder listing needs of one entry (plan 0050, section 4b): is
-- it a folder, its size, when it was last modified; links followed.
-- 'Nothing' when it cannot be had. A few directory-package queries here
-- (one @stat@ on POSIX).
listStat :: FilePath -> IO (Maybe (Bool, Integer, UTCTime))
listStat path = handle (\(_ :: SomeException) -> pure Nothing) $ do
  d <- doesDirectoryExist path
  sz <- if d then pure 0 else getFileSize path
  mt <- getModificationTime path
  pure (Just (d, sz, mt))

statEntry :: FilePath -> IO (Maybe EntryStat)
statEntry path = handle (\(_ :: SomeException) -> pure Nothing) $ do
  isLink <- pathIsSymbolicLink path
  if isLink
    then pure (Just EntryOther)
    else do
      isDir <- doesDirectoryExist path
      if isDir
        then pure (Just EntryDir)
        else do
          isFile <- doesFileExist path
          if isFile
            then Just . EntryFile <$> getFileSize path
            else pure (Just EntryOther)

-- | A file opened by 'rawOpenRead' or 'rawCreateNew' (a kernel32 handle).
-- See the POSIX twin for why: "System.Directory"'s and GHC's Handles'
-- calls into the system can hold the whole runtime while one blocks; these
-- are @safe@ calls, so only the calling thread waits.
newtype RawFile = RawFile HANDLE

invalidHandle :: HANDLE
invalidHandle = nullPtr `plusPtr` (-1)

-- | Open a regular file (a disk file) to read.
rawOpenRead :: FilePath -> IO RawFile
rawOpenRead path = withLongPath path $ \p -> do
  -- GENERIC_READ; share read, write and delete; OPEN_EXISTING;
  -- FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN
  h <- c_CreateFileW p 0x80000000 7 nullPtr 3 0x08000080 nullPtr
  if h == invalidHandle then winError "rawOpenRead" (Just path) else do
    ty <- c_GetFileType h
    if ty == 1 then pure (RawFile h) else do  -- FILE_TYPE_DISK
      _ <- c_CloseHandle h
      ioError (IOError Nothing InappropriateType "rawOpenRead" "not a regular file" Nothing (Just path))

-- | Create a new file to write; fails if the name is taken.
rawCreateNew :: FilePath -> IO RawFile
rawCreateNew path = withLongPath path $ \p -> do
  -- GENERIC_WRITE; share read; CREATE_NEW; FILE_ATTRIBUTE_NORMAL
  h <- c_CreateFileW p 0x40000000 1 nullPtr 1 0x80 nullPtr
  if h == invalidHandle then winError "rawCreateNew" (Just path) else pure (RawFile h)

-- | Read at most @n@ bytes; empty at the end of the file.
rawRead :: RawFile -> Int -> IO BS.ByteString
rawRead (RawFile h) n =
  BSI.createAndTrim (max 0 n) $ \buf -> alloca $ \pn -> do
    ok <- c_ReadFile h buf (fromIntegral (max 0 n)) pn nullPtr
    if ok == 0 then winError "rawRead" Nothing else fromIntegral <$> peek pn

-- | Write all of the bytes.
rawWrite :: RawFile -> BS.ByteString -> IO ()
rawWrite (RawFile h) bs = BU.unsafeUseAsCStringLen bs $ \(p, len) -> alloca $ \pn ->
  let go :: Ptr Word8 -> Int -> IO ()
      go _ 0 = pure ()
      go q k = do
        ok <- c_WriteFile h q (fromIntegral (min k 0x40000000)) pn nullPtr
        if ok == 0 then winError "rawWrite" Nothing else do
          w <- fromIntegral <$> peek pn
          if w <= 0 then ioError (userError "rawWrite: no progress") else go (q `plusPtr` w) (k - w)
  in go (castPtr p) len

-- | Close the file.
rawClose :: RawFile -> IO ()
rawClose (RawFile h) = do
  ok <- c_CloseHandle h
  when (ok == 0) (winError "rawClose" Nothing)

-- | Delete a file or a symbolic link (a directory link or junction too,
-- as itself: never what it points to).
removeFileSafe :: FilePath -> IO ()
removeFileSafe path = withLongPath path $ \p -> do
  ok <- c_DeleteFileW p
  when (ok == 0) $ do
    code <- c_GetLastError
    a <- c_GetFileAttributesW p
    -- FILE_ATTRIBUTE_DIRECTORY and FILE_ATTRIBUTE_REPARSE_POINT
    if a /= 0xFFFFFFFF && a .&. 0x10 /= 0 && a .&. 0x400 /= 0
      then do ok2 <- c_RemoveDirectoryW p
              when (ok2 == 0) (winError "removeFile" (Just path))
      else winErrorCode code "removeFile" (Just path)

-- | Delete an empty folder.
removeDirSafe :: FilePath -> IO ()
removeDirSafe path = withLongPath path $ \p -> do
  ok <- c_RemoveDirectoryW p
  when (ok == 0) (winError "removeDirectory" (Just path))

-- | Rename a file or folder, as 'System.Directory.renamePath' does here
-- (MOVEFILE_REPLACE_EXISTING: a file at the new name is replaced); across
-- drives it fails with an 'UnsupportedOperation' error.
renamePathSafe :: FilePath -> FilePath -> IO ()
renamePathSafe from to =
  withLongPath from $ \f -> withLongPath to $ \t -> do
    ok <- c_MoveFileExW f t 1
    when (ok == 0) (winError "renamePath" (Just from))

-- | Rename a file or folder, never replacing (MoveFileExW without
-- MOVEFILE_REPLACE_EXISTING: a taken name fails with 'AlreadyExists'; a
-- change of case only of the same file is allowed by Windows itself).
renameNoReplaceSafe :: FilePath -> FilePath -> IO ()
renameNoReplaceSafe from to =
  withLongPath from $ \f -> withLongPath to $ \t -> do
    ok <- c_MoveFileExW f t 0
    when (ok == 0) (winError "renamePath" (Just to))

-- | Which file a path names, not following a final reparse point (the
-- volume serial number and the file index): two paths with the same
-- identity are the same file.
data FileIdentity = FileIdentity !Integer !Integer
  deriving (Eq, Show)

-- | 'Nothing' when nothing is at the path; any other failure is thrown.
pathIdentity :: FilePath -> IO (Maybe FileIdentity)
pathIdentity path = withLongPath path $ \p -> do
  -- no access; share read, write and delete; OPEN_EXISTING;
  -- FILE_FLAG_BACKUP_SEMANTICS (folders too) | FILE_FLAG_OPEN_REPARSE_POINT
  h <- c_CreateFileW p 0 7 nullPtr 3 0x02200000 nullPtr
  if h == invalidHandle
    then do
      code <- c_GetLastError
      if code == 2 || code == 3 then pure Nothing else winErrorCode code "pathIdentity" (Just path)
    else (`finally'` c_CloseHandle h) $ allocaBytes 52 $ \info -> do
      ok <- c_GetFileInformationByHandle h info
      if ok == 0 then winError "pathIdentity" (Just path) else do
        vol <- peekByteOff info 28 :: IO Word32
        hi <- peekByteOff info 44 :: IO Word32
        lo <- peekByteOff info 48 :: IO Word32
        pure (Just (FileIdentity (toInteger vol) (toInteger hi * 4294967296 + toInteger lo)))
  where
    finally' act cleanup = do
      r <- try act
      _ <- cleanup
      either (\e -> throwIO (e :: SomeException)) pure r

-- | Stop a child process. Windows has no process groups to signal: this
-- ends git itself ('terminateProcess'); a process it started of its own
-- (none, with the filters and hooks the badges switch off) would live on.
killProcessTree :: ProcessHandle -> IO ()
killProcessTree ph = () <$ (try (terminateProcess ph) :: IO (Either SomeException ()))

-- | A path as the wide-character calls take it. Past MAX_PATH a path needs
-- the extended-length prefix (as "System.Directory" adds it), and a
-- prefixed path is taken literally: no relative parts, no forward slashes,
-- no @.@ or @..@. So it is made absolute and normal first
-- ('GetFullPathNameW', the same rules the calls apply to a short path),
-- and only then prefixed. A path already prefixed (@\\?\@) or naming a
-- device (@\\.\@) is left as it is.
withLongPath :: FilePath -> (CWString -> IO a) -> IO a
withLongPath p act = winLongPath p >>= \lp -> withCWString lp act

winLongPath :: FilePath -> IO FilePath
winLongPath p
  | "\\\\?\\" `isPrefixOf` p || "\\\\.\\" `isPrefixOf` p = pure p
  | otherwise = do
      full <- fullPathName p
      pure $ if "\\\\?\\" `isPrefixOf` full || "\\\\.\\" `isPrefixOf` full || utf16Len full < 248
        then full else case full of
        (d : ':' : '\\' : _) | isAlpha d -> "\\\\?\\" ++ full
        ('\\' : '\\' : rest) -> "\\\\?\\UNC\\" ++ rest
        _ -> full
  where
    utf16Len = sum . map (\c -> if fromEnum c > 0xFFFF then 2 else 1 :: Int)

-- | 'GetFullPathNameW': the absolute, normalised form of a path (no file
-- system access). The path itself when the call fails.
fullPathName :: FilePath -> IO FilePath
fullPathName p = withCWString p $ \cp -> do
  n <- c_GetFullPathNameW cp 0 nullPtr nullPtr
  if n == 0 then pure p else
    allocaArray (fromIntegral n + 1) $ \buf -> do
      m <- c_GetFullPathNameW cp (n + 1) buf nullPtr
      if m == 0 || m > n then pure p else peekCWStringLen (buf, fromIntegral m)

winError :: String -> Maybe FilePath -> IO a
winError loc path = c_GetLastError >>= \code -> winErrorCode code loc path

-- A Win32 error as the 'IOException' "System.Directory" would raise (the
-- types the callers test: does not exist, already exists, cross-device).
winErrorCode :: DWORD -> String -> Maybe FilePath -> IO a
winErrorCode code loc path = ioError (IOError Nothing ty loc msg Nothing path)
  where
    (ty, msg) = case code of
      2   -> (NoSuchThing, "does not exist")
      3   -> (NoSuchThing, "does not exist")
      5   -> (PermissionDenied, "access denied")
      17  -> (UnsupportedOperation, "cannot move the file to a different disk drive")
      32  -> (ResourceBusy, "in use by another program")
      33  -> (ResourceBusy, "locked by another program")
      39  -> (ResourceExhausted, "the disk is full")
      80  -> (AlreadyExists, "already exists")
      112 -> (ResourceExhausted, "the disk is full")
      145 -> (UnsatisfiedConstraints, "the folder is not empty")
      183 -> (AlreadyExists, "already exists")
      123 -> (InvalidArgument, "the name is not valid")
      206 -> (InvalidArgument, "the name is too long")
      267 -> (InappropriateType, "the folder name is not valid, or it is not a folder")
      _   -> (OtherError, "Windows error " ++ show code)

-- | Restrict a path to its owner. A no-op here: Windows has no POSIX mode
-- bits, and the equivalent — editing the path's ACL — needs advapi32 and a
-- SID lookup for a directory that already lives inside the per-user profile
-- (@%LOCALAPPDATA%@), which other users cannot traverse by default. The
-- POSIX twin does the real work; keeping the export means "Cmedit.App" needs
-- no @#ifdef@ around the journal directory.
setPrivateMode :: FilePath -> IO ()
setPrivateMode _ = pure ()

setPrivateFileMode :: FilePath -> IO ()
setPrivateFileMode _ = pure ()

-- | The terminal panel's private directory needs POSIX ownership and mode
-- bits; there is no terminal panel here ('ptySupported' is 'False'), so
-- these refuse, and the driver makes no private directory.
pathStat :: FilePath -> IO (Maybe PathStat)
pathStat _ = pure Nothing

currentUid :: IO Int
currentUid = pure (-1)

-- | This machine's name (@COMPUTERNAME@), or "" when it is not set.
hostName :: IO String
hostName = maybe "" id <$> lookupEnv "COMPUTERNAME"

mkdirPrivate :: FilePath -> IO (Either String ())
mkdirPrivate _ = pure (Left "no private directories on Windows")

writeNewPrivate :: FilePath -> BS.ByteString -> IO (Either String ())
writeNewPrivate _ _ = pure (Left "no private files on Windows")

------------------------------------------------------------------------------
-- Local graphics transfer (kitty t=t auto-deleted temporary file)

-- | Medium used by 'writeKittyLocal': POSIX shared memory (@t=s@) or an
-- auto-deleted temporary file (@t=t@).
data KittyLocalKind = KittyLocalShm | KittyLocalTemp
  deriving (Eq, Show)

-- | Write raw pixel bytes into a fresh one-shot temp file inside the user's
-- temp directory with @tty-graphics-protocol@ in its name (required by the
-- kitty graphics spec so the terminal unlinks it safely after reading).
writeKittyLocal :: BS.ByteString -> IO (Maybe (KittyLocalKind, String))
writeKittyLocal bs = handle (\(e :: SomeException) -> case fromException e of Just (_ :: SomeAsyncException) -> throwIO e; Nothing -> pure Nothing) $ do
  tmpDir <- getTemporaryDirectory
  (path, h) <- openBinaryTempFile tmpDir "cmedit-tty-graphics-protocol-.bin"
  (BS.hPut h bs >> hClose h) `onException` (hClose h >> unlinkKittyLocal KittyLocalTemp path)
  pure (Just (KittyLocalTemp, path))

-- | Best-effort cleanup for a transfer file created by 'writeKittyLocal'.
unlinkKittyLocal :: KittyLocalKind -> String -> IO ()
unlinkKittyLocal _ path =
  void (try (removeFile path) :: IO (Either SomeException ()))

------------------------------------------------------------------------------
-- Pseudo-terminal (stubs until ConPTY)

data Pty = Pty

ptySupported :: Bool
ptySupported = False

ptySpawn
  :: FilePath -> [String] -> [(String, String)] -> FilePath -> (Int, Int)
  -> IO (Either String Pty)
ptySpawn _ _ _ _ _ = pure (Left "The terminal panel is not available on Windows yet.")

ptyRead :: Pty -> IO BS.ByteString
ptyRead _ = pure BS.empty

ptyWrite :: Pty -> BS.ByteString -> IO ()
ptyWrite _ _ = pure ()

ptyResize :: Pty -> (Int, Int) -> (Int, Int) -> IO ()
ptyResize _ _ _ = pure ()

ptyPid :: Pty -> Int
ptyPid Pty = 0

ptyForeground :: Pty -> IO (Maybe Int)
ptyForeground _ = pure Nothing

ptySignal :: Pty -> PtySignal -> IO ()
ptySignal _ _ = pure ()

ptySignalGroup :: Int -> PtySignal -> IO Bool
ptySignalGroup _ _ = pure False

ptyGroupAlive :: Int -> IO Bool
ptyGroupAlive _ = pure False

ptyReap :: Pty -> IO (Maybe Int)
ptyReap _ = pure Nothing

ptyClose :: Pty -> IO ()
ptyClose _ = pure ()

procClockTicks :: Int
procClockTicks = 100

------------------------------------------------------------------------------
-- Control socket (stubs on Windows)

data CtlServer = CtlServer

ctlListen :: FilePath -> IO (Either String CtlServer)
ctlListen _ = pure (Left "The terminal panel is not available on Windows yet.")

ctlAccept :: CtlServer -> IO Handle
ctlAccept _ = ioError (userError "The terminal panel is not available on Windows yet.")

ctlCloseServer :: CtlServer -> IO ()
ctlCloseServer CtlServer = pure ()

ctlConnect :: FilePath -> IO (Either String Handle)
ctlConnect _ = pure (Left "The terminal panel is not available on Windows yet.")
