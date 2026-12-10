{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns, ScopedTypeVariables #-}
-- | Git status badges for the folder view (plan 0049, section 5).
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
  , gitStatusIn
  , gitArgs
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
import qualified GHC.Foreign as GF
import GHC.IO.Encoding (getFileSystemEncoding)
import System.Directory (canonicalizePath, doesPathExist)
import System.Environment (getEnvironment)
import System.Exit (ExitCode(..))
import System.FilePath (splitDirectories, takeDirectory, (</>))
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
  , gmRoot  :: !FilePath            -- ^ The work tree's top (for the index poll).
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

-- | The badges of one folder's tiles, given its components below the work
-- tree's top and the records with their paths decoded. A record for a
-- tile is its own badge; one deeper inside a folder tile counts toward
-- that folder's aggregate (ignored ones do not); one for a folder that
-- holds the folder shown (an untracked or ignored one) marks every tile.
gitMarksFor :: [FilePath] -> [(GitKind, FilePath)] -> (M.Map FilePath GitBadge, Maybe GitKind)
gitMarksFor rel recs = foldl' step (M.empty, Nothing) recs
  where
    n = length rel
    step (!m, !al) (k, p) =
      let isDirRec = not (null p) && last p == '/'
          comps = filter (not . null) (splitOn '/' p)
      in if take n comps == rel && length comps > n
           then let name = comps !! n
                    inside = length comps > n + 1
                in if inside && k == GkIgnored then (m, al)
                   else (M.insertWith better name (GitBadge k inside) m, al)
           else if isDirRec && comps == take (length comps) rel && k `elem` [GkUntracked, GkIgnored]
             then (m, Just (maybe k (max k) al))
             else (m, al)
    -- a tile's own state wins over what is inside it; else the higher kind
    better new old
      | gbInside new /= gbInside old = if gbInside new then old else new
      | otherwise = if gbKind new >= gbKind old then new else old

splitOn :: Char -> String -> [String]
splitOn c s = case break (== c) s of
  (a, _ : rest) -> a : splitOn c rest
  (a, []) -> [a]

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

-- | Most output read from one run; past it the run is stopped and the
-- badges read so far are kept.
maxGitOutput :: Int
maxGitOutput = 8 * 1024 * 1024

-- | Longest a run may take.
gitTimeoutUs :: Int
gitTimeoutUs = 5000000

-- | The work tree holding a (canonical) folder: the nearest folder upward
-- with a @.git@ entry (a folder, or a file for a worktree or submodule).
-- Nothing inside a @.git@ folder itself, and nothing outside a work tree:
-- then no process is started at all.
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

-- | The arguments: no optional locks (a status must never hold the index
-- lock against the user's own git), no file-system monitor (a hook the
-- repository's configuration could name), every path verbatim, NUL-ended,
-- ignored files by their matching pattern, untracked folders whole, and
-- only what is under the folder shown.
gitArgs :: [String]
gitArgs =
  [ "--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.quotePath=false"
  , "status", "--porcelain=v1", "-z", "--ignored=matching", "--untracked-files=normal", "--", "." ]

-- | Run git status for folder @dir@ (git at @exe@): its badges, or why
-- there are none. Never throws (a kill passes through, stopping git).
gitStatusIn :: FilePath -> FilePath -> IO GitResult
gitStatusIn exe dir0 = handle onErr $ do
  dir <- canonicalizePath dir0
  mroot <- findRepoRoot dir
  case mroot of
    Nothing -> pure GitNoRepo
    Just root -> case relDirIn root dir of
      Nothing -> pure GitNoRepo
      Just rel -> do
        env0 <- getEnvironment
        let env = [ kv | kv@(k, _) <- env0, k `notElem` ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OPTIONAL_LOCKS"] ]
                  ++ [("GIT_OPTIONAL_LOCKS", "0"), ("GIT_TERMINAL_PROMPT", "0")]
        r <- runBounded exe gitArgs dir env
        case r of
          Left why -> pure (GitFailed why)
          Right (out, cut) -> do
            enc <- getFileSystemEncoding
            let decode b = BS.useAsCStringLen b (GF.peekCStringLen enc)
                ents = parsePorcelainZ out
            recs <- fmap concat $ mapM (\e -> case classifyXY (geX e) (geY e) of
                                                 Just k -> (\p -> [(k, p)]) <$> decode (gePath e)
                                                 Nothing -> pure []) ents
            let (tiles, al) = gitMarksFor rel recs
            pure (GitOk (GitMarks tiles al root cut))
  where
    -- (a kill is passed on, never turned into an answer)
    onErr :: SomeException -> IO GitResult
    onErr e
      | Just (_ :: SomeAsyncException) <- fromException e = throwIO e
      | otherwise = pure (GitFailed (take 200 (show e)))

-- Run a program and read at most 'maxGitOutput' of its standard output
-- within 'gitTimeoutUs'; standard error is read and dropped, standard input
-- is empty. A run cut at the cap is stopped and what came is returned
-- (marked); a timeout or a failing exit is an error. A kill of the calling
-- thread stops the program too.
runBounded :: FilePath -> [String] -> FilePath -> [(String, String)] -> IO (Either String (BS.ByteString, Bool))
runBounded exe args dir env =
  withCreateProcess (proc exe args) { cwd = Just dir, env = Just env, std_in = NoStream
                                    , std_out = CreatePipe, std_err = CreatePipe } $ \_ mOut mErr ph ->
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
            if cut then stop ph >> pure (Right (out, True)) else do
              code <- waitForProcess ph
              pure $ case code of
                ExitSuccess -> Right (out, False)
                ExitFailure n -> Left ("git exited with " ++ show n)
          case res of
            Just r -> pure r
            Nothing -> stop ph >> pure (Left "git took too long")
  where
    stopOnKill ph act = act `catch` \e -> stop ph >> throwIO (e :: SomeException)
    stop ph = void (try (terminateProcess ph) :: IO (Either SomeException ()))
    ignore :: SomeException -> IO ()
    ignore _ = pure ()
    drain h = do
      b <- BS.hGetSome h 65536
      if BS.null b then hClose h else drain h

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
