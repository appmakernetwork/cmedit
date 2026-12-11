{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns, ScopedTypeVariables, OverloadedStrings #-}
-- | Git status badges for the folder view (plan 0050, section 5).
--
-- The pure part reads @git status --porcelain=v1 -z@ (NUL-separated, so
-- names with spaces, quotes or newlines arrive intact) and maps its
-- repository-relative paths onto the tiles of one folder: a file's own
-- state, a folder's aggregate of what changed inside it, or the whole folder
-- untracked or ignored. The IO part finds the repository (no process at all
-- outside one), runs git with a timeout and an output cap, and decodes the
-- paths as the file system's names.
module Cmedit.GitStatus
  ( GitKind(..)
  , GitBadge(..)
  , GitMarks(..)
  , GitEntry(..)
  , GitResult(..)
  , noMarks
  , parsePorcelainZ
  , classifyXY
  , gitMarksFor
  , relDirIn
  , badgeIn
  , badgeLetter
  , badgeLabel
    -- * IO
  , findRepoRoot
  , findGit
  , gitStatusIn
  , gitStatusWith
  , gitArgs
  , gitSafety
  , filterOverrides
  , untrustedFilters
  , maxGitOutput
  , gitTimeoutUs
  ) where

import Control.Concurrent (forkIO)
import Control.Exception (SomeException, SomeAsyncException, catch, fromException, handle, throwIO, try)
import Control.Monad (void)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BS8
import Data.List (foldl')
import qualified Data.Map.Strict as M
import Data.Maybe (isJust)
import qualified Data.Set as S
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TEE
import qualified GHC.Foreign as GF
import GHC.IO.Encoding (getFileSystemEncoding)
import System.Directory (canonicalizePath, doesPathExist, findExecutablesInDirectories)
import System.Environment (getEnvironment)
import System.Exit (ExitCode(..))
import System.FilePath (getSearchPath, isAbsolute, splitDirectories, takeDirectory, (</>))
import System.Info (os)

import Cmedit.Term (killProcessTree)
import System.IO (hClose, hSetBinaryMode, Handle)
import System.Process
import System.Timeout (timeout)

------------------------------------------------------------------------------
-- The model

-- | What git says about a path, in increasing priority (a folder's
-- aggregate badge is its highest).
data GitKind = GkIgnored | GkUntracked | GkAdded | GkModified | GkConflict
  deriving (Eq, Ord, Show, Enum, Bounded)

-- | A tile's badge: the kind, and whether it is the aggregate of what is
-- inside a folder (drawn as a dot) rather than the item's own state (a
-- letter).
data GitBadge = GitBadge
  { gbKind   :: !GitKind
  , gbInside :: !Bool
  } deriving (Eq, Ord, Show)

-- | One folder's badges: by tile name, and a state the whole folder is in
-- (inside an untracked or ignored folder every tile is).
data GitMarks = GitMarks
  { gmTiles :: !(M.Map FilePath GitBadge)
  , gmAll   :: !(Maybe GitKind)
  , gmIndex :: !FilePath            -- ^ The repository's index file (the freshness poll watches its mtime).
  , gmTrunc :: !Bool                -- ^ git said more than 'maxGitOutput': some badges may be missing.
  } deriving (Eq, Show)

noMarks :: GitMarks
noMarks = GitMarks M.empty Nothing "" False

-- | One record of the porcelain output: the two status letters, the path
-- (relative to the work tree's top, @/@-separated, a trailing @/@ for a
-- folder git reports whole), and a rename's or copy's original path.
data GitEntry = GitEntry
  { geX    :: !Char
  , geY    :: !Char
  , gePath :: !BS.ByteString
  , geOrig :: !(Maybe BS.ByteString)
  } deriving (Eq, Show)

-- | What one run found.
data GitResult
  = GitNoRepo              -- ^ Not in a work tree, or git is not installed: no badges.
  | GitFailed !String      -- ^ git ran and failed (a repository it refuses, a timeout).
  | GitOk !GitMarks
  deriving (Eq, Show)

------------------------------------------------------------------------------
-- Parsing

-- | The records of @git status --porcelain=v1 -z@ output. Each is @XY
-- path@ and a NUL; a rename or copy (@R@ or @C@ in either column) is
-- followed by its original path and a NUL. A malformed record is skipped,
-- and so is an unfinished one at the end (output cut at the cap).
parsePorcelainZ :: BS.ByteString -> [GitEntry]
parsePorcelainZ bs = go fields
  where
    -- the piece after the last NUL is unfinished (or empty)
    fields = case BS.split 0 bs of
      [] -> []
      fs -> init fs
    go (f : rest)
      | BS.length f >= 4, BS8.index f 2 == ' ' =
          let x = BS8.index f 0
              y = BS8.index f 1
              path = BS.drop 3 f
          in if x `elem` ("RC" :: String) || y `elem` ("RC" :: String)
               then case rest of
                      (o : rest') -> GitEntry x y path (Just o) : go rest'
                      [] -> []
               else GitEntry x y path Nothing : go rest
      | otherwise = go rest
    go [] = []

-- | The badge kind for a record's two letters: an unmerged pair is a
-- conflict; @??@ untracked; @!!@ ignored; a change in the work tree is
-- modified; a change only in the index is added (staged).
classifyXY :: Char -> Char -> Maybe GitKind
classifyXY x y
  | [x, y] `elem` ["DD", "AU", "UD", "UA", "DU", "AA", "UU"] = Just GkConflict
  | x == '?' && y == '?' = Just GkUntracked
  | x == '!' && y == '!' = Just GkIgnored
  | y `elem` ("MDT" :: String) = Just GkModified
  | x `elem` ("MADRCT" :: String) = Just GkAdded
  | otherwise = Nothing

-- | The folder's components below the work tree's top, when it is inside
-- it (both paths canonical).
relDirIn :: FilePath -> FilePath -> Maybe [FilePath]
relDirIn root dir =
  let r = splitDirectories root
      d = splitDirectories dir
  in if take (length r) d == r then Just (drop (length r) d) else Nothing

-- | The badges of one folder's tiles, given the folder's path below the work
-- tree's top as git writes it (@a/b/@, or empty for the top itself) and the
-- records. Works on the raw bytes: only records under the folder are
-- looked at, only the next path component is kept (a tile's name), so a
-- status of a hundred thousand paths costs a pass over its bytes and a map
-- of the folder's tiles, never a decoded string per path. A record for a
-- tile is its own badge; one deeper inside a folder tile counts toward that
-- folder's aggregate (ignored ones do not); one for a folder that holds the
-- folder shown (an untracked or ignored one) marks every tile.
gitMarksFor :: BS.ByteString -> [(GitKind, BS.ByteString)] -> (M.Map BS.ByteString GitBadge, Maybe GitKind)
gitMarksFor prefix recs = foldl' step (M.empty, Nothing) recs
  where
    n = BS.length prefix
    step (!m, !al) (k, p)
      | prefix `BS.isPrefixOf` p, BS.length p > n =
          let rest = BS.drop n p
              (name, after) = BS.break (== 0x2f) rest
              inside = BS.length after > 1          -- more than the folder's own trailing '/'
          in if BS.null name || (inside && k == GkIgnored) then (m, al)
             else let !name' = BS.copy name
                  in (M.insertWith better name' (GitBadge k inside) m, al)
      | BS.isSuffixOf "/" p, p `BS.isPrefixOf` prefix, k == GkUntracked || k == GkIgnored =
          (m, Just (maybe k (max k) al))
      | otherwise = (m, al)
    -- a tile's own state wins over what is inside it; else the higher kind
    better new old
      | gbInside new /= gbInside old = if gbInside new then old else new
      | otherwise = if gbKind new >= gbKind old then new else old

-- | A tile's badge in a folder's marks.
badgeIn :: GitMarks -> FilePath -> Maybe GitBadge
badgeIn gm name = case M.lookup name (gmTiles gm) of
  Just b -> Just b
  Nothing -> fmap (\k -> GitBadge k False) (gmAll gm)

-- | The letter a badge shows (an aggregate shows a dot instead).
badgeLetter :: GitKind -> Char
badgeLetter k = case k of
  GkModified -> 'M'
  GkAdded -> 'A'
  GkUntracked -> 'U'
  GkConflict -> '!'
  GkIgnored -> 'I'

-- | In words, for the status line.
badgeLabel :: GitBadge -> String
badgeLabel (GitBadge k inside) = case (k, inside) of
  (GkModified, False) -> "modified"
  (GkAdded, False) -> "staged"
  (GkUntracked, False) -> "untracked"
  (GkConflict, False) -> "conflicted"
  (GkIgnored, _) -> "ignored"
  (GkModified, True) -> "changes inside"
  (GkAdded, True) -> "staged changes inside"
  (GkUntracked, True) -> "untracked files inside"
  (GkConflict, True) -> "conflicts inside"

------------------------------------------------------------------------------
-- IO
--
-- Trust. The folder view may show any folder: one just downloaded or
-- unpacked, someone else's. A repository's own configuration (its
-- @.git/config@, what that includes, a worktree's or a submodule's) can
-- name commands that @git status@ would run: a clean filter or a long-running
-- filter process for paths its @.gitattributes@ mark (git re-hashes a file
-- whose stat data changed, as unpacking changes it), an fsmonitor hook, a
-- hook run when the index is written, a submodule's own status with its own
-- filters, a lazy fetch in a partial clone. None of that may run because a
-- folder was looked at. So the badges' git runs with:
--
-- * every filter defined by the repository (any scope but system, global
--   and the command line, which are the user's own) switched off with empty
--   @clean@, @smudge@ and @process@ and @required=false@ (git treats an empty
--   command as none), the names read first with @git config --show-scope@,
--   which runs nothing; a name @-c@ cannot express (an @=@ or a newline in
--   it), or more than 'maxFilterNames', and there is no status at all;
-- * no fsmonitor, no hooks (@core.hooksPath@ pointed nowhere on POSIX; no
--   index write in any case: @--no-optional-locks@), no submodules
--   (@--ignore-submodules=all@: no recursion into them), no renames (no
--   blob reads, so nothing to fetch), no transport (@GIT_ALLOW_PROTOCOL@
--   naming none, @GIT_NO_LAZY_FETCH@), no implicit bare repositories
--   (@safe.bareRepository=explicit@), no pager, no prompt;
-- * the work tree and the repository as git itself sees them
--   (@rev-parse@), so a stray @.git@ or a @core.worktree@ elsewhere cannot
--   put the badges on the wrong tiles.

-- | Most output read from one run; past it the run is stopped and the
-- badges read so far are kept. (Only the folder's own records are kept
-- from it, as bytes: see 'gitMarksFor'.)
maxGitOutput :: Int
maxGitOutput = 16 * 1024 * 1024

-- | Longest a run may take.
gitTimeoutUs :: Int
gitTimeoutUs = 5000000

-- | Most filter names a repository may define for the badges still to run.
maxFilterNames :: Int
maxFilterNames = 64

-- | Most address space a git run may have, in KiB (POSIX; 'runBounded').
-- A repository can make git read an endless file as configuration,
-- attributes or a ref (@core.attributesFile = /dev/zero@, a symlinked
-- @.git/info/attributes@ or @commondir@), and git then allocates several
-- GB a second until the timeout; capped, it dies within a fraction of a
-- second. 1 GiB covers a large repository's status with room to spare
-- (15 000 files: 125 MB resident) once glibc's per-thread arenas, which
-- reserve 64 MiB of address space each for git's 20 preload threads, are
-- limited ('gitEnv').
gitAddressSpaceKiB :: Int
gitAddressSpaceKiB = 1024 * 1024

-- | git, from the absolute entries of PATH only: never the current
-- directory (Windows' own search tries it first) or a relative entry.
findGit :: IO (Maybe FilePath)
findGit = findInPath "git"

findInPath :: String -> IO (Maybe FilePath)
findInPath name = do
  dirs <- filter isAbsolute <$> getSearchPath
  r <- try (findExecutablesInDirectories dirs name) :: IO (Either SomeException [FilePath])
  pure $ case r of
    Right (g : _) -> Just g
    _ -> Nothing

-- | Is there a @.git@ entry here or above (a folder, or a file for a
-- worktree or submodule)? The cheap check before any process: none is
-- started outside a work tree, or inside a @.git@ folder itself.
findRepoRoot :: FilePath -> IO (Maybe FilePath)
findRepoRoot dir
  | ".git" `elem` splitDirectories dir = pure Nothing
  | otherwise = go (0 :: Int) dir
  where
    go k d
      | k > 256 = pure Nothing
      | otherwise = do
          there <- either (const False) id <$> (try (doesPathExist (d </> ".git")) :: IO (Either SomeException Bool))
          if there then pure (Just d)
          else let up = takeDirectory d
               in if up == d then pure Nothing else go (k + 1) up

-- | Options every run takes (before the command).
gitSafety :: [String]
gitSafety =
  [ "--no-pager", "--no-optional-locks"
  -- (empty rather than "false": before git 2.36 core.fsmonitor was a hook
  -- path, which "false" would name; empty means none in every version)
  , "-c", "core.fsmonitor=", "-c", "core.quotePath=false"
  , "-c", "safe.bareRepository=explicit", "-c", "submodule.recurse=false"
  , "-c", "status.submoduleSummary=false"
  -- pack windows small, so a big pack fits under the address-space cap
  , "-c", "core.packedGitWindowSize=32m", "-c", "core.packedGitLimit=256m" ]
  ++ (if isWindows then [] else ["-c", "core.hooksPath=/dev/null"])

-- | The status command (after 'gitSafety' and the filter overrides).
gitArgs :: [String]
gitArgs =
  [ "status", "--porcelain=v1", "-z", "--ignored=matching", "--untracked-files=normal"
  , "--ignore-submodules=all", "--no-renames", "--", "." ]

-- | Switch off each named filter.
filterOverrides :: [String] -> [String]
filterOverrides names = concat
  [ ["-c", "filter." ++ n ++ ".clean=", "-c", "filter." ++ n ++ ".smudge="
    , "-c", "filter." ++ n ++ ".process=", "-c", "filter." ++ n ++ ".required=false"]
  | n <- names ]

-- | The filter names defined outside the user's own scopes, from
-- @git config -z --show-scope --get-regexp '^filter\.'@ output (records of
-- scope, NUL, key, newline, value, NUL), or 'Nothing' when one of them
-- cannot be switched off with @-c@ or there are too many.
--
-- A name is passed back only when every byte is an ASCII letter, digit or
-- one of @._+\@/-@: those bytes reach git unchanged on every platform (an
-- argument is re-encoded in the locale encoding on POSIX and goes through
-- UTF-16 and CreateProcess quoting on Windows, so a non-ASCII name, or one
-- with quotes, backslashes or wildcards, could arrive as other bytes and the
-- override would name a different filter while the real one ran). Any
-- other byte, valid UTF-8 or not, fails closed: no status for that
-- repository. Real filter names (@lfs@, @git-crypt@) are unaffected.
untrustedFilters :: BS.ByteString -> Maybe [String]
untrustedFilters out =
  let fields = BS.split 0 out
      pairs (sc : kv : rest) = (sc, kv) : pairs rest
      pairs _ = []
      names = S.toList (S.fromList
        [ BS.drop 7 (BS.take (BS.length key - BS.length var - 1) key)
        | (sc, kv) <- pairs fields
        , sc `notElem` ["system", "global", "command"]
        , let key = BS.takeWhile (/= 0x0a) kv
              var = snd (BS.breakEnd (== 0x2e) key)
        , "filter." `BS.isPrefixOf` key, BS.length key > 7 + BS.length var ])
      ok nm = not (BS.null nm) && BS.all safeByte nm
      safeByte b = (b >= 0x30 && b <= 0x39) || (b >= 0x41 && b <= 0x5a) || (b >= 0x61 && b <= 0x7a)
                   || b `elem` [0x2e, 0x5f, 0x2b, 0x40, 0x2f, 0x2d]   -- . _ + @ / -
  in if length names > maxFilterNames || not (all ok names) then Nothing
     else Just (map BS8.unpack names)

-- | Run git status for folder @dir@ (git at @exe@): its badges, or why
-- there are none. Never throws (a kill passes through, stopping git and
-- whatever it started).
gitStatusIn :: FilePath -> FilePath -> IO GitResult
gitStatusIn = gitStatusWith (\_ -> pure True)

-- | 'gitStatusIn', told by @firstFor root@ whether this is the session's
-- first status of the repository at @root@ (it answers once with 'True' per
-- root, remembering the root). Only that first run, and only with the
-- address space capped (POSIX, through @sh@), is retried after timing out:
-- the retry is for a cold disk cache, and a repository whose warm status
-- always outlasts 'gitTimeoutUs' must not cost two timeouts on every
-- trigger; uncapped (Windows, or no @sh@) a second run would double the
-- time a runaway git may take.
gitStatusWith :: (FilePath -> IO Bool) -> FilePath -> FilePath -> IO GitResult
gitStatusWith firstFor exe dir0 = handle onErr $ do
  dir <- canonicalizePath dir0
  mroot <- findRepoRoot dir
  case mroot of
    Nothing -> pure GitNoRepo
    Just _ -> do
      env <- gitEnv
      -- POSIX: through sh, to cap git's address space first (no sh on
      -- PATH: git uncapped, still bounded by the timeout)
      msh <- if isWindows then pure Nothing else findInPath "sh"
      let git args = case msh of
            Just sh -> runBounded sh (["-c", capScript, exe] ++ gitSafety ++ args) dir env
            Nothing -> runBounded exe (gitSafety ++ args) dir env
      -- where git itself puts the work tree and the repository
      r1 <- git ["rev-parse", "--show-toplevel", "--absolute-git-dir"]
      case r1 of
        Right (out, False, ExitSuccess) | [topB, gdB] <- BS8.lines out -> do
          top <- canonicalizePath =<< decodeName topB
          gitDir <- decodeName gdB
          case relDirIn top dir of
            Nothing -> pure GitNoRepo
            Just rel -> do
              prefix <- BS.concat <$> mapM (\c -> (<> "/") <$> encodeName c) rel
              -- the repository's filters, read (reading runs nothing)
              r2 <- git ["config", "-z", "--show-scope", "--includes", "--get-regexp", "^filter\\."]
              let filters = case r2 of
                    Right (out2, False, ExitSuccess) -> untrustedFilters out2
                    Right (_, False, ExitFailure 1) -> Just []      -- none defined
                    _ -> Nothing
              case filters of
                Nothing -> pure (GitFailed "the repository's filters cannot be switched off")
                Just names -> do
                  -- a cold cache can make a big repository's first status
                  -- outlast the timeout; the second run is warm, so retry
                  -- once per repository per session, and only capped (see
                  -- 'gitStatusWith'). The root's one retry is claimed only
                  -- when a run has actually timed out, so a run killed by a
                  -- newer request (or one that finished) never spends it.
                  let status = git (filterOverrides names ++ gitArgs)
                  r3 <- status >>= \r -> case r of
                    Left why | why == tooLongMsg, isJust msh -> do
                      first <- firstFor top
                      if first then status else pure r
                    _ -> pure r
                  case r3 of
                    Left why -> pure (GitFailed why)
                    Right (_, False, ExitFailure c) -> pure (GitFailed ("git exited with " ++ show c))
                    Right (out3, cut, _) -> do
                      let recs = [ (k, gePath e) | e <- parsePorcelainZ out3, Just k <- [classifyXY (geX e) (geY e)] ]
                          (tiles, al) = gitMarksFor prefix recs
                      named <- mapM (\(b, v) -> (\nm -> (nm, v)) <$> decodeName b) (M.toList tiles)
                      let !tm = M.fromList named
                      pure (GitOk (GitMarks tm al (gitDir </> "index") cut))
        Right _ -> pure GitNoRepo
        Left why -> pure (GitFailed why)
  where
    -- (a kill is passed on, never turned into an answer)
    onErr :: SomeException -> IO GitResult
    onErr e
      | Just (_ :: SomeAsyncException) <- fromException e = throwIO e
      | otherwise = pure (GitFailed (take 200 (show e)))

-- The shell's part: cap the address space (ulimit -v, KiB), then become
-- git ($0) with its arguments. A shell whose ulimit fails runs git
-- uncapped rather than not at all.
capScript :: String
capScript = "ulimit -v " ++ show gitAddressSpaceKiB ++ " 2>/dev/null; exec \"$0\" \"$@\""

-- The environment: the session's repository overrides gone, no prompt,
-- no transport, no lazy fetch; on POSIX at most two malloc arenas, so the
-- address-space cap is spent on data, not on reservations.
gitEnv :: IO [(String, String)]
gitEnv = do
  env0 <- getEnvironment
  let drop_ = [ "GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OPTIONAL_LOCKS"
              , "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_ALLOW_PROTOCOL"
              , "GIT_NO_LAZY_FETCH", "GIT_TERMINAL_PROMPT", "GIT_PAGER", "PAGER", "MALLOC_ARENA_MAX" ]
  pure ([ kv | kv@(k, _) <- env0, k `notElem` drop_ ]
        ++ [ ("GIT_OPTIONAL_LOCKS", "0"), ("GIT_TERMINAL_PROMPT", "0")
           , ("GIT_ALLOW_PROTOCOL", "cmedit-none"), ("GIT_NO_LAZY_FETCH", "1") ]
        ++ [ ("MALLOC_ARENA_MAX", "2") | not isWindows ])

isWindows :: Bool
isWindows = os == "mingw32"

-- | A name as git writes it, to a path: UTF-8 on Windows (git's own
-- encoding there), the file system's encoding elsewhere (undecodable bytes
-- kept, as the directory listing keeps them).
decodeName :: BS.ByteString -> IO FilePath
decodeName b
  | isWindows = pure (T.unpack (TE.decodeUtf8With TEE.lenientDecode b))
  | otherwise = do
      enc <- getFileSystemEncoding
      BS.useAsCStringLen b (GF.peekCStringLen enc)

encodeName :: FilePath -> IO BS.ByteString
encodeName p
  | isWindows = pure (TE.encodeUtf8 (T.pack p))
  | otherwise = do
      enc <- getFileSystemEncoding
      GF.withCStringLen enc p BS.packCStringLen

-- Run a program and read at most 'maxGitOutput' of its standard output
-- within 'gitTimeoutUs'; standard error is read and dropped, standard input
-- is empty. The output, whether it was cut at the cap (the program is then
-- stopped), and how it exited; a timeout is an error. The program runs in a
-- process group of its own, and a cap, a timeout or a kill of the calling
-- thread stops the group ('killProcessTree').
runBounded :: FilePath -> [String] -> FilePath -> [(String, String)] -> IO (Either String (BS.ByteString, Bool, ExitCode))
runBounded exe args dir env =
  withCreateProcess (proc exe args) { cwd = Just dir, env = Just env, std_in = NoStream
                                    , std_out = CreatePipe, std_err = CreatePipe
                                    , create_group = True } $ \_ mOut mErr ph ->
    stopOnKill ph $ do
      case mErr of
        Just herr -> void $ forkIO $ handle ignore $ hSetBinaryMode herr True >> drain herr
        Nothing -> pure ()
      case mOut of
        Nothing -> pure (Left "no output")
        Just hout -> do
          hSetBinaryMode hout True
          res <- timeout gitTimeoutUs $ do
            (out, cut) <- readCapped hout
            if cut then killProcessTree ph >> pure (Right (out, True, ExitFailure 0)) else do
              code <- waitForProcess ph
              pure (Right (out, False, code))
          case res of
            Just r -> pure r
            Nothing -> killProcessTree ph >> pure (Left tooLongMsg)
  where
    stopOnKill ph act = act `catch` \e -> killProcessTree ph >> throwIO (e :: SomeException)
    ignore :: SomeException -> IO ()
    ignore _ = pure ()
    drain h = do
      b <- BS.hGetSome h 65536
      if BS.null b then hClose h else drain h

-- | What a run that outlasted 'gitTimeoutUs' reports.
tooLongMsg :: String
tooLongMsg = "git took too long"

-- Read until end of file or the cap.
readCapped :: Handle -> IO (BS.ByteString, Bool)
readCapped h = go [] 0
  where
    go acc n = do
      b <- BS.hGetSome h 65536
      if BS.null b then pure (BS.concat (reverse acc), False)
      else let n' = n + BS.length b
           in if n' > maxGitOutput then pure (BS.concat (reverse (BS.take (maxGitOutput - n) b : acc)), True)
              else go (b : acc) n'
