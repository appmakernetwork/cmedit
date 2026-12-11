{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Moving and copying files between folders (plan 0050, section 1): the IO
-- half, run by the driver as one background job ('runSteps').
--
-- The rules this module keeps:
--
-- * __Nothing half-written under a real name.__ A file is copied to a
--   hidden part name (@.name.cmedit-part@) beside its destination and
--   renamed into place only once its bytes, mode and mtime are there; a
--   folder is built under a part name and renamed into place at the end.
--   A cancelled or failed copy removes its part.
-- * __Symbolic links are copied as links__, never followed, so a copy cannot
--   loop or escape the tree; deleting one unlinks it ('deleteOnePath').
-- * __A move is a rename.__ Only when the rename fails because source and
--   destination are on different filesystems ('isCrossDevice') does it copy,
--   and the source is deleted only after the copy fully succeeded; a copy
--   that did not is removed again, so a failed move leaves the source as it
--   was.
-- * __Replace is undoable until it succeeds.__ What is in the way is renamed
--   aside first and deleted only after the new item is complete and in
--   place; when the step fails (an incomplete folder copy included) or is
--   cancelled it is put back. The rename aside and the put-back run masked,
--   so a kill in between cannot strand the original under its aside name.
-- * __Permissions never widen.__ A file's mode is copied onto its part as
--   soon as the part exists, before any byte is written.
-- * __Nothing is left behind silently.__ A part or aside name that could
--   not be removed (or put back) is reported through 'envLeftover', named.
-- * __One failure does not stop the rest__: each step's outcome is
--   recorded; cancellation is cooperative (checked between steps and every
--   chunk of a file), so its report is exact.
--
-- * __Nothing that can block holds the whole program.__ Bytes are read and
--   written, parts and asides renamed, and anything deleted through
--   "Cmedit.Term"'s safe calls ('RawFile', 'removeFileSafe',
--   'renameNoReplaceSafe': a rename never replaces what is at the new name,
--   atomically where the kernel can), never Handles or "System.Directory": their system
--   calls are unsafe foreign calls, and one sleeping in the kernel (the
--   unlink of a cancelled multi-gigabyte part, a throttled write) stops
--   every thread at the next garbage collection. A part is created
--   exclusively and never truncated (GHC's WriteMode truncates even a new
--   file, which on ext4 makes the close queue the whole file for writing
--   and the unlink of a cancelled part wait for all of it).
--
-- Portable: "System.Directory" for listings and metadata, "Cmedit.Term"
-- for 'statEntry' (one @lstat@ on POSIX) and the safe calls; no @unix@
-- imports.
module Cmedit.FileCopy
  ( OpEnv(..)
  , defaultEnv
  , runSteps
  , copyItem
  , moveItem
  , measureTree
  , isCrossDevice
  , partName
  , isPartName
  , DeleteOutcome(..)
  , deleteOnePath
  , removeTreeSafe
  , copyChunkBytes
  , tempName
  , maxTempNameBytes
  ) where

import Control.Exception (Exception, SomeException, SomeAsyncException, IOException, fromException, toException, throwIO, try, mask, mask_, uninterruptibleMask_)
import Control.Monad (forM, forM_, unless, when)
import qualified Data.ByteString as BS
import Data.Char (toLower)
import Data.IORef
import Data.List (isInfixOf, isPrefixOf, isSuffixOf)
import System.Directory
import System.Info (os)
import System.FilePath (takeDirectory, takeFileName, (</>))
import System.IO.Error (ioeGetErrorType, ioeGetErrorString, isDoesNotExistError, isAlreadyExistsError)
import GHC.IO.Exception (IOErrorType(..), IOException(ioe_description))

import Cmedit.FileOps
import Cmedit.Term
  ( EntryStat(..), statEntry, RawFile, rawOpenRead, rawCreateNew, rawRead, rawWrite, rawClose
  , removeFileSafe, removeDirSafe, renameNoReplaceSafe )

-- | What a run needs from the driver: the rename to use (a test seam: a
-- rename that fails as across filesystems exercises the copy fallback),
-- whether the user asked to cancel, and where progress goes (called often;
-- the receiver throttles), and where a name left on disk against the rules
-- is reported (a part or aside that could not be removed or put back, with
-- why).
data OpEnv = OpEnv
  { envRename   :: FilePath -> FilePath -> IO ()
  , envCancel   :: IO Bool
  , envProgress :: Progress -> IO ()
  , envLeftover :: FilePath -> String -> IO ()
  }

defaultEnv :: OpEnv
defaultEnv = OpEnv renameNoReplaceSafe (pure False) (const (pure ())) (\_ _ -> pure ())

-- | Bytes read and written at a time (and the cancellation granularity).
copyChunkBytes :: Int
copyChunkBytes = 1024 * 1024

data Cancelled = Cancelled deriving Show
instance Exception Cancelled

-- A failure inside a step, with the reason to report.
newtype StepFail = StepFail String deriving Show
instance Exception StepFail

-- The part name was taken between 'freePart' and the exclusive create: what
-- is there is not ours, so nothing removes it ('leafCopy').
data PartTaken = PartTaken deriving Show
instance Exception PartTaken

------------------------------------------------------------------------------
-- The run

-- | Carry out the steps in order. Returns each step's outcome (by source),
-- whether the run was cancelled, and the names left on disk that should not
-- have been (with why; normally none). Never throws for a file-system
-- error: those are outcomes.
runSteps :: OpEnv -> OpMode -> [Step] -> IO ([(FilePath, ItemOutcome)], Bool, [(FilePath, String)])
runSteps env0 mode steps = do
  leftRef <- newIORef []
  let env = env0 { envLeftover = \p why -> modifyIORef' leftRef ((p, why) :) >> envLeftover env0 p why }
  (res, cancelled) <- runSteps' env mode steps
  left <- reverse <$> readIORef leftRef
  pure (res, cancelled, left)

runSteps' :: OpEnv -> OpMode -> [Step] -> IO ([(FilePath, ItemOutcome)], Bool)
runSteps' env mode steps = do
  prog <- newIORef emptyProgress { prItemsTotal = length steps }
  let report = readIORef prog >>= envProgress env
  -- A copy measures what it will write first, so the bytes line is honest.
  totals <- if mode == OpCopy
              then try (mapM (\s -> measureTree (envCancel env) (stSrc s)) steps)
              else pure (Right (map (const 0) steps))
  case totals of
    Left Cancelled -> pure ([ (stSrc s, IOCancelled) | s <- steps ], True)
    Right bs -> do
      modifyIORef' prog (\p -> p { prBytesTotal = sum bs, prCounting = False })
      report
      let go [] acc = pure (reverse acc, False)
          go (s : rest) acc = do
            c <- envCancel env
            if c then pure (reverse acc ++ [ (stSrc x, IOCancelled) | x <- s : rest ], True) else do
              r <- try (runStep env prog report mode s)
              case r of
                Left Cancelled -> pure (reverse acc ++ [ (stSrc x, IOCancelled) | x <- s : rest ], True)
                Right o -> do
                  modifyIORef' prog (\p -> p { prItemsDone = prItemsDone p + 1 })
                  report
                  go rest ((stSrc s, o) : acc)
      go steps []

-- One step, with what was in the way moved aside for a Replace.
runStep :: OpEnv -> IORef Progress -> IO () -> OpMode -> Step -> IO ItemOutcome
runStep env prog report mode st = do
  r <- trySync $ withAside env (stReplace st) (stDest st) $ case mode of
    -- A Replace is strict: an incomplete copy never takes the place of what
    -- it replaces (the aside is put back instead).
    OpCopy -> do
      fails <- copyItem env prog report (stReplace st) (stSrc st) (stDest st)
      pure (copyOutcome (stDest st) fails)
    OpMove -> moveItem env prog report (stSrc st) (stDest st)
  pure $ case r of
    Right o -> o
    Left e -> IOFailed (reason e)
  where
    copyOutcome dest [] = IODone dest
    copyOutcome _ ((p, why) : more) =
      IOFailed ("copied, but not " ++ takeFileName p ++ " inside it: " ++ why
                ++ (if null more then "" else " (+" ++ show (length more) ++ " more)"))

-- | Move @src@ to @dest@ (a full path that must be free): a rename, or across
-- filesystems a copy and then the source's deletion.
moveItem :: OpEnv -> IORef Progress -> IO () -> FilePath -> FilePath -> IO ItemOutcome
moveItem env prog report src dest = do
  taken <- pathTaken dest
  when taken $ throwIO (StepFail (takeFileName dest ++ " already exists"))
  gone <- not <$> pathTaken src
  when gone $ throwIO (StepFail "no longer exists")
  r <- try (envRename env src dest)
  case r of
    Right () -> pure (IODone dest)
    Left e
      | isCrossDevice e -> do
          bytes <- measureTree (envCancel env) src
          modifyIORef' prog (\p -> p { prBytesTotal = prBytesTotal p + bytes })
          report
          -- strict: a copy with a failure inside is discarded before it
          -- reaches the real name, and the source stays
          _ <- copyItem env prog report True src dest
          d <- deleteOnePath src
          case d of
            DelErr why -> pure (IOFailed ("copied, but could not delete the original: " ++ why))
            _ -> pure (IODone dest)
      | otherwise -> throwIO e

-- | Is this a rename refused because source and destination are on
-- different filesystems (EXDEV on POSIX, ERROR_NOT_SAME_DEVICE on Windows)?
isCrossDevice :: IOException -> Bool
isCrossDevice e =
  ioeGetErrorType e == UnsupportedOperation
  || any (`isInfixOf` msg) ["cross-device", "different disk drive", "not same device", "exdev"]
  where msg = map toLower (ioeGetErrorString e ++ " " ++ show e)

-- | Copy @src@ to @dest@ (a full path that must be free). Returns the
-- entries inside a folder that could not be copied (the rest of the folder
-- is); throws for a failure of the item itself, having removed its part.
-- @strict@: any failure inside fails the item instead, and the incomplete
-- copy is removed before it ever reaches @dest@ (a move, a Replace).
copyItem :: OpEnv -> IORef Progress -> IO () -> Bool -> FilePath -> FilePath -> IO [(FilePath, String)]
copyItem env prog report strict src dest = do
  taken <- pathTaken dest
  when taken $ throwIO (StepFail (takeFileName dest ++ " already exists"))
  st <- entryOf src
  case st of
    Nothing -> throwIO (StepFail "no longer exists")
    Just EntryDir -> do
      part <- freePart dest
      createDirectory part
      root <- caseKey part
      fails <- copyDirContents env prog report root src part `onFail` discard env part
      case fails of
        ((p, why) : more) | strict -> do
          discard env part
          throwIO (StepFail ("could not copy " ++ takeFileName p ++ ": " ++ why
                             ++ (if null more then "" else " (+" ++ show (length more) ++ " more)")))
        _ -> pure ()
      copyMetaAfter True src part
      renameNoReplace part dest `onFail` discard env part
      pure fails
    Just _ -> do
      part <- freePart dest
      leafCopy env prog report src part
      renameNoReplace part dest `onFail` discard env part
      pure []

-- A folder's entries into an existing folder: each failure is recorded and
-- the rest go on (cancellation does not: it unwinds the whole item). @root@
-- is the part folder being built ('caseKey'): on a case-insensitive
-- filesystem a source spelled differently could still contain it, and the
-- walk must not copy the copy into itself.
copyDirContents :: OpEnv -> IORef Progress -> IO () -> FilePath -> FilePath -> FilePath -> IO [(FilePath, String)]
copyDirContents env prog report root src dst = do
  names <- listDirectory src
  fmap concat $ forM names $ \n -> do
    c <- envCancel env
    when c $ throwIO Cancelled
    let s = src </> n; d = dst </> n
    r <- trySync $ do
      st <- entryOf s
      case st of
        Nothing -> throwIO (StepFail "no longer exists")
        Just EntryDir -> do
          k <- caseKey s
          when (k == root) $ throwIO (StepFail "is the copy being made")
          createDirectory d
          inner <- copyDirContents env prog report root s d
          copyMetaAfter True s d
          pure inner
        Just _ -> do
          -- inside a part folder: the file still lands under its name only
          -- once it is whole
          part <- freePart d
          leafCopy env prog report s part
          renameNoReplace part d `onFail` discard env part
          pure []
    case r of
      Right inner -> pure inner
      Left e | Just Cancelled <- fromException e -> throwIO Cancelled
             | otherwise -> pure [(s, reason e)]

-- 'copyLeaf' to a part name, removing the part on any failure or
-- cancellation, but only one it created: a failure before the exclusive
-- create (the source unreadable, not a regular file, the name taken:
-- 'PartTaken') leaves whatever is under that name alone, as it may be
-- another program's.
leafCopy :: OpEnv -> IORef Progress -> IO () -> FilePath -> FilePath -> IO ()
leafCopy env prog report src part = mask $ \restore -> do
  created <- newIORef False
  r <- try (restore (copyLeaf env prog report created src part))
  case r of
    Left e
      | Just PartTaken <- fromException e -> throwIO (StepFail "its temporary name was taken meanwhile")
      | otherwise -> do
          made <- readIORef created
          when made $ uninterruptibleMask_ (discard env part)
          throwIO (e :: SomeException)
    Right () -> pure ()

-- A symbolic link (as a link), or a regular file's bytes, mode and mtime,
-- at @part@, which it creates (exclusively: 'PartTaken' if the name is
-- taken). Anything else (a pipe, a device) is refused: reading one could
-- block or never end.
-- @created@ is set the moment the part exists (masked with the create, so
-- a kill cannot fall between them).
copyLeaf :: OpEnv -> IORef Progress -> IO () -> IORef Bool -> FilePath -> FilePath -> IO ()
copyLeaf env prog report created src part = do
  link <- pathIsSymbolicLink src
  if link
    then do
      target <- getSymbolicLinkTarget src
      toDir <- either (const False) id <$> trySync (doesDirectoryExist src)
      mask_ $ do
        exclusive (if toDir then createDirectoryLink target part else createFileLink target part)
        writeIORef created True
    else do
      st <- entryOf src
      case st of
        Just (EntryFile _) -> pure ()
        _ -> throwIO (StepFail "not a regular file")
      withRaw (rawOpenRead src) $ \hi ->
        withRaw (exclusive (rawCreateNew part) <* writeIORef created True) $ \ho -> do
          -- the mode first, so the bytes are never readable more widely
          -- than the original's (Windows: after, as its read-only
          -- attribute could refuse the writes)
          unless windows $ () <$ trySync (copyPermissions src part)
          let loop = do
                c <- envCancel env
                when c $ throwIO Cancelled
                chunk <- rawRead hi copyChunkBytes
                unless (BS.null chunk) $ do
                  rawWrite ho chunk
                  modifyIORef' prog (\p -> p { prBytesDone = prBytesDone p + fromIntegral (BS.length chunk) })
                  report
                  loop
          loop
      copyMetaAfter windows src part
  where
    exclusive act = act `catchIO` \e -> throwIO (if isAlreadyExistsError e then toException PartTaken else toException e)
    catchIO :: IO a -> (IOException -> IO a) -> IO a
    catchIO a h = try a >>= either h pure

-- Open, use, close. A close that fails after the use succeeded fails it
-- (for a file being written that can be a late write error: a full disk, a
-- network file system); after a failure the close's own error is dropped.
withRaw :: IO RawFile -> (RawFile -> IO a) -> IO a
withRaw open act = mask $ \restore -> do
  f <- open
  r <- try (restore (act f))
  case r of
    Left e -> do
      _ <- try (rawClose f) :: IO (Either SomeException ())
      throwIO (e :: SomeException)
    Right v -> rawClose f >> pure v

-- Once the contents are written: the mtime, then (folders, and files on
-- Windows) the mode, all of it ('copyPermissions': owner, group and other
-- bits), best effort (a filesystem without them is no failure). A folder
-- takes its mode last, as a read-only one would refuse its own entries.
copyMetaAfter :: Bool -> FilePath -> FilePath -> IO ()
copyMetaAfter withMode src dst = do
  _ <- trySync (getModificationTime src >>= setModificationTime dst)
  when withMode $ () <$ trySync (copyPermissions src dst)

windows :: Bool
windows = os == "mingw32"

-- | Bytes of regular files at or under a path, links not followed.
measureTree :: IO Bool -> FilePath -> IO Integer
measureTree cancel p = do
  c <- cancel
  when c $ throwIO Cancelled
  st <- entryOf p
  case st of
    Just (EntryFile n) -> pure n
    Just EntryDir -> do
      r <- trySync (listDirectory p)
      case r of
        Left _ -> pure 0
        Right ns -> sum <$> mapM (\n -> measureTree cancel (p </> n)) ns
    _ -> pure 0

------------------------------------------------------------------------------
-- Replace: move aside, put back on failure

-- Run @act@ (which puts a new item at @dest@) with whatever is at @dest@
-- renamed aside. Success deletes the aside; any failure, cancellation or
-- kill puts it back. Masked: a kill between the rename aside and the 'try'
-- cannot strand it, and the put-back cannot be interrupted.
withAside :: OpEnv -> Bool -> FilePath -> IO a -> IO a
withAside _ False _ act = act
withAside env True dest act = do
  there <- pathTaken dest
  if not there then act else mask $ \restore -> do
    aside <- freeTemp dest "old"
    renameNoReplaceSafe dest aside
    r <- try (restore act)
    case r of
      Left e -> do
        note <- uninterruptibleMask_ (putBack aside)
        case note of
          Nothing -> throwIO (e :: SomeException)
          Just why -> do
            envLeftover env aside why
            -- the step's own reason, and where the original is
            case fromException e of
              Just (StepFail m) -> throwIO (StepFail (m ++ "; the original is at " ++ takeFileName aside ++ " (" ++ why ++ ")"))
              _ -> throwIO e
      Right v -> do
        d <- deleteOnePath aside
        case d of
          DelErr why -> envLeftover env aside ("could not delete the replaced item: " ++ why)
          _ -> pure ()
        pure v
  where
    -- the new item is not there (a failure removes its part before the
    -- rename into place): the original goes back. If something is at @dest@
    -- after all (a kill right after the rename into place), the original is
    -- kept aside rather than lost.
    putBack aside = do
      taken <- pathTaken dest
      if taken then pure (Just "kept: the new item had already arrived") else do
        b <- try (renameNoReplaceSafe aside dest)
        pure $ case b of
          Right () -> Nothing
          Left io -> Just ("could not put it back: " ++ ioReason io)

------------------------------------------------------------------------------
-- Names and small helpers

-- | The hidden name a copy is written under before it is renamed into place.
partName :: FilePath -> FilePath
partName dest = tempName dest "part" 0

-- | The @n@th hidden working name beside @dest@ for @tag@ (@part@: a copy
-- being written; @old@: what a Replace moved aside): @.name.cmedit-part@,
-- @.name.cmedit-part1@, ...; when that would pass a file name's limit
-- ('maxTempNameBytes', NAME_MAX), a short @.cmedit-part-N@ instead.
tempName :: FilePath -> String -> Int -> FilePath
tempName dest tag n =
  let long = "." ++ takeFileName dest ++ ".cmedit-" ++ tag ++ (if n == 0 then "" else show n)
      short = ".cmedit-" ++ tag ++ "-" ++ show n
  in takeDirectory dest </> (if utf8Len long > maxTempNameBytes then short else long)
  where
    utf8Len = sum . map (\c -> let o = fromEnum c
                                in if o < 0x80 then 1 else if o < 0x800 then 2
                                   else if o < 0x10000 then 3 else 4 :: Int)

-- | The longest file name (in bytes, UTF-8; Windows counts UTF-16 units, no
-- more than this) a working name may have.
maxTempNameBytes :: Int
maxTempNameBytes = 255

-- | Is this one of our part (or set-aside) names (a leftover of a crash)?
isPartName :: FilePath -> Bool
isPartName p = let n = takeFileName p
                   core = dropWhileEnd' (== '-') (stripNum n)
               in "." `isPrefixOf` n && any (`isSuffixOf` core) [".cmedit-part", ".cmedit-old"]
  where stripNum = reverse . dropWhile (`elem` ("0123456789" :: String)) . reverse
        dropWhileEnd' f = reverse . dropWhile f . reverse

freePart :: FilePath -> IO FilePath
freePart dest = freeTemp dest "part"

freeTemp :: FilePath -> String -> IO FilePath
freeTemp dest tag = go (0 :: Int)
  where
    go n | n > 999 = throwIO (StepFail "no free temporary name")
         | otherwise = do
             let cand = tempName dest tag n
             t <- pathTaken cand
             if t then go (n + 1) else pure cand

-- A rename that never replaces: rename(2) replaces a file silently, so a
-- name that appeared meanwhile is an error instead.
--
-- Not atomic: between the check and the rename another program could
-- create @to@, and the rename would then replace it (a file) or fail (a
-- non-empty folder). Closing that needs renameat2(RENAME_NOREPLACE) /
-- MoveFileEx without MOVEFILE_REPLACE_EXISTING, which "System.Directory"
-- does not offer; the window is one system call wide and only another
-- program writing the same new name at that instant can hit it.
renameNoReplace :: FilePath -> FilePath -> IO ()
renameNoReplace from to = do
  r <- try (renameNoReplaceSafe from to)
  case r of
    Left e | isAlreadyExistsError e -> throwIO (StepFail (takeFileName to ++ " already exists"))
           | otherwise -> throwIO e
    Right () -> pure ()

-- Is anything (a broken link included) at this path?
pathTaken :: FilePath -> IO Bool
pathTaken p = do
  l <- trySync (pathIsSymbolicLink p)
  case l of
    Right True -> pure True
    _ -> either (const False) id <$> trySync (doesPathExist p)

entryOf :: FilePath -> IO (Maybe EntryStat)
entryOf = statEntry

-- Remove an incomplete part; one that cannot be removed is reported.
discard :: OpEnv -> FilePath -> IO ()
discard env p = do
  d <- deleteOnePath p
  case d of
    DelErr why -> envLeftover env p ("could not remove an incomplete copy: " ++ why)
    _ -> pure ()

-- Like 'onException', for the cleanup of a part: the handler runs with
-- asynchronous exceptions masked, uninterruptibly (a second kill must not
-- leave the part).
onFail :: IO a -> IO () -> IO a
onFail act cleanup = mask $ \restore -> do
  r <- try (restore act)
  case r of
    Left e -> uninterruptibleMask_ cleanup >> throwIO (e :: SomeException)
    Right v -> pure v

-- A path as compared for "is this the folder being built": canonical and
-- case-folded (conservative on a case-sensitive filesystem, where only a
-- sibling differing from a part name by case alone would match).
caseKey :: FilePath -> IO FilePath
caseKey p = do
  c <- trySync (canonicalizePath p)
  pure (map toLower (either (const p) id c))

reason :: SomeException -> String
reason e
  | Just (StepFail s) <- fromException e = s
  | Just io <- fromException e = ioReason io
  | otherwise = show e

-- The system's words for an IO failure without the path we already name.
ioReason :: IOException -> String
ioReason io
  | isDoesNotExistError io = "no longer exists"
  | isAlreadyExistsError io = "already exists"
  -- ('rawOpenRead' on what turned out not to be a regular file)
  | ioeGetErrorType io == InappropriateType, not (null (ioe_description io)) = ioe_description io
  | otherwise = let s = ioeGetErrorString io
                in if null s then show io else s

-- 'try' that lets asynchronous exceptions (a kill) through.
trySync :: IO a -> IO (Either SomeException a)
trySync act = do
  r <- try act
  case r of
    Left e | Just (_ :: SomeAsyncException) <- fromException e -> throwIO e
           | Just Cancelled <- fromException e -> throwIO Cancelled
    _ -> pure r

------------------------------------------------------------------------------
-- Deleting

-- | Outcome of deleting one path on disk.
data DeleteOutcome
  = DelOk
  | DelMissing
  | DelErr !String
  deriving (Eq, Show)

-- | Delete a single path safely: symlinks (to files, to directories, or
-- broken) are unlinked directly with 'removeFileSafe' and never followed or
-- recursed into; missing paths are reported as 'DelMissing' rather than a
-- generic IO failure; async exceptions pass through. Safe calls only
-- ('removeTreeSafe'): deleting a large file can take the kernel seconds.
deleteOnePath :: FilePath -> IO DeleteOutcome
deleteOnePath path = do
  isLink <- trySync (pathIsSymbolicLink path)
  case isLink of
    Left err
      | isNotFound err -> pure DelMissing
      | otherwise      -> pure (DelErr (show err))
    Right True -> do
      r <- trySync (removeFileSafe path)
      pure $ case r of
        Right () -> DelOk
        Left err | isNotFound err -> DelMissing
                 | otherwise      -> DelErr (show err)
    Right False -> do
      isDir <- trySync (doesDirectoryExist path)
      case isDir of
        Left err
          | isNotFound err -> pure DelMissing
          | otherwise      -> pure (DelErr (show err))
        Right d -> do
          r <- trySync (if d then removeTreeSafe path else removeFileSafe path)
          pure $ case r of
            Right () -> DelOk
            Left err | isNotFound err -> DelMissing
                     | otherwise      -> DelErr (show err)
  where
    isNotFound e = maybe False isDoesNotExistError (fromException e)


-- | Delete a folder and everything in it with the safe calls (what
-- 'removeDirectoryRecursive' does, without its unsafe ones). A symbolic
-- link inside is unlinked as itself, never followed; an entry that
-- vanishes meanwhile is no failure; the first real failure stops it, and
-- is what is reported (an entry that cannot even be looked at says why,
-- rather than the folder later being "not empty").
removeTreeSafe :: FilePath -> IO ()
removeTreeSafe dir = do
  names <- listDirectory dir
  forM_ names $ \n -> do
    let p = dir </> n
    st <- entryOf p
    case st of
      Nothing -> do
        -- 'statEntry' says Nothing for any failure: ask again for the reason
        r <- try (pathIsSymbolicLink p)
        case r of
          Left e | not (isDoesNotExistError e) -> throwIO e
          _ -> pure ()
      Just EntryDir -> removeTreeSafe p
      Just _ -> do
        r <- try (removeFileSafe p)
        case r of
          Left e | not (isDoesNotExistError e) -> throwIO e
          _ -> pure ()
  removeDirSafe dir
