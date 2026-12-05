{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Linux @\/proc@ process-tree sampling and parsers (plan 0046 §7).
--
-- Portable source: uses only GHC boot libraries and "Cmedit.Term" for
-- 'procClockTicks'. On systems without @\/proc@ (macOS, BSD, Windows)
-- 'sampleTree' returns a snapshot with an empty process list.
module Cmedit.ProcStat
  ( sampleTree
  , sampleTreeScan
  , parseStat
  , parseStatus
  , parseIo
  ) where

import Control.Exception (IOException, try)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BS8
import Data.Char (isDigit)
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TEE
import Data.Time.Clock.POSIX (getPOSIXTime)
import Data.Word (Word8)
import GHC.Clock (getMonotonicTime)
import GHC.Conc (getNumProcessors)
import System.Directory (doesDirectoryExist, doesFileExist, listDirectory)
import System.IO (IOMode(..), withBinaryFile)

import Cmedit.Term (procClockTicks)
import Cmedit.TermTypes (ProcSample(..), ProcSnapshot(..))

-- | Safety bounds on the walked process tree.
maxTreeProcs :: Int
maxTreeProcs = 4096

maxTreeDepth :: Int
maxTreeDepth = 64

maxCmdlineChars :: Int
maxCmdlineChars = 512

-- | The most of @\/proc\/\<pid\>\/cmdline@ read (it may be as long as
-- @ARG_MAX@); 'formatCmdline' keeps less than this.
maxCmdlineBytes :: Int
maxCmdlineBytes = 4096

-- | The most threads of one process whose @children@ files are read: a
-- JVM's fifteen thousand threads would otherwise cost a hundred
-- milliseconds a sample. Children a later thread forked are missed.
maxTaskThreads :: Int
maxTaskThreads = 256

-- | Parse @\/proc\/\<pid\>\/stat@. The @comm@ field is delimited by the first
-- @(@ and the /last/ @)@ so process names containing spaces or @)@ parse
-- accurately. Fields filled from @status@/@io@/@cmdline@ start at their
-- defaults ('psRss' = 0, 'psHwm' = 0, 'psReadBytes' = -1, 'psWriteBytes' = -1,
-- 'psCmdline' = empty).
parseStat :: BS.ByteString -> Maybe ProcSample
parseStat bs = do
  openIdx  <- BS.elemIndex 0x28 bs       -- '('
  closeIdx <- BS.elemIndexEnd 0x29 bs    -- ')'
  if closeIdx <= openIdx
    then Nothing
    else do
      pid <- parseExactInt (stripSpaces (BS.take openIdx bs))
      let !commBs = BS.take (closeIdx - openIdx - 1) (BS.drop (openIdx + 1) bs)
          !comm   = T.copy (TE.decodeUtf8With TEE.lenientDecode commBs)
          !rest   = BS.drop (closeIdx + 1) bs
      -- Fields after ')':
      --   0: state, 1: ppid, 2: pgid, ..., 11: utime, 12: stime,
      --   ..., 17: num_threads, ..., 19: starttime
      (stChar, ppid, pgid, utime, stime, nthreads, startTicks) <- scanStatFields rest
      pure ProcSample
        { psPid        = pid
        , psPpid       = ppid
        , psPgid       = pgid
        , psComm       = comm
        , psCmdline    = T.empty
        , psState      = stChar
        , psCpuTicks   = utime + stime
        , psStartTicks = startTicks
        , psRss        = 0
        , psHwm        = 0
        , psThreads    = max 1 nthreads
        , psReadBytes  = -1
        , psWriteBytes = -1
        }

scanStatFields :: BS.ByteString -> Maybe (Char, Int, Int, Int, Int, Int, Int)
scanStatFields = go 0 '?' 0 0 0 0 1 0
  where
    go :: Int -> Char -> Int -> Int -> Int -> Int -> Int -> Int
       -> BS.ByteString -> Maybe (Char, Int, Int, Int, Int, Int, Int)
    go !idx !st !ppid !pgid !ut !stm !nth !start !bs
      | idx > 19 = Just (st, ppid, pgid, ut, stm, nth, start)
      | otherwise =
          let !bs1 = dropAsciiSpaces bs
          in if BS.null bs1
               then Nothing
               else
                 let !(tok, remBs) = BS.break isAsciiSpace bs1
                 in case idx of
                      0  -> case BS8.uncons tok of
                              Nothing     -> Nothing
                              Just (c, _) -> go 1 c ppid pgid ut stm nth start remBs
                      1  -> parseExactInt tok >>= \v -> go 2 st v pgid ut stm nth start remBs
                      2  -> parseExactInt tok >>= \v -> go 3 st ppid v ut stm nth start remBs
                      11 -> parseExactInt tok >>= \v -> go 12 st ppid pgid v stm nth start remBs
                      12 -> parseExactInt tok >>= \v -> go 13 st ppid pgid ut v nth start remBs
                      17 -> parseExactInt tok >>= \v -> go 18 st ppid pgid ut stm v start remBs
                      19 -> parseExactInt tok >>= \v -> Just (st, ppid, pgid, ut, stm, nth, v)
                      _  -> go (idx + 1) st ppid pgid ut stm nth start remBs

-- | Parse @\/proc\/\<pid\>\/status@, updating 'psRss', 'psHwm' (converting kB
-- to bytes) and 'psThreads'.
parseStatus :: BS.ByteString -> ProcSample -> ProcSample
parseStatus bs0 s0 = foldLines step s0 bs0
  where
    step !s !line
      | Just rest <- BS.stripPrefix "VmRSS:" line
      , Just kb   <- parseLeadingInt rest
      = s { psRss = kb * 1024 }
      | Just rest <- BS.stripPrefix "VmHWM:" line
      , Just kb   <- parseLeadingInt rest
      = s { psHwm = kb * 1024 }
      | Just rest <- BS.stripPrefix "Threads:" line
      , Just n    <- parseLeadingInt rest
      = s { psThreads = n }
      | otherwise = s

-- | Parse @\/proc\/\<pid\>\/io@, updating 'psReadBytes' and 'psWriteBytes'.
parseIo :: BS.ByteString -> ProcSample -> ProcSample
parseIo bs0 s0 = foldLines step s0 bs0
  where
    step !s !line
      | Just rest <- BS.stripPrefix "read_bytes:" line
      , Just n    <- parseLeadingInt rest
      = s { psReadBytes = n }
      | Just rest <- BS.stripPrefix "write_bytes:" line
      , Just n    <- parseLeadingInt rest
      = s { psWriteBytes = n }
      | otherwise = s

-- | Sample the process tree rooted at @shellPid@ (the shell and every
-- descendant). Walks @\/proc\/\<pid\>\/task\/\<tid\>\/children@ when
-- available, falling back to scanning @\/proc\/[0-9]*@ and reconstructing the
-- ppid tree when the @children@ files are missing. Returns an empty process
-- list when @\/proc@ is absent.
sampleTree :: Int -> Maybe Int -> IO ProcSnapshot
sampleTree shellPid fgPgid = sampleTreeWith False shellPid fgPgid

-- | Same as 'sampleTree', but forces the @\/proc\/[0-9]*@ scan path (useful
-- for testing and benchmarking the fallback on kernels that do provide
-- @children@ files).
sampleTreeScan :: Int -> Maybe Int -> IO ProcSnapshot
sampleTreeScan shellPid fgPgid = sampleTreeWith True shellPid fgPgid

sampleTreeWith :: Bool -> Int -> Maybe Int -> IO ProcSnapshot
sampleTreeWith forceScan shellPid fgPgid = do
  !tMono <- getMonotonicTime
  !tWall <- realToFrac <$> getPOSIXTime
  hasProc <- doesDirectoryExist "/proc"
  if not hasProc
    then do
      cpus <- max 1 <$> getNumProcessors
      pure ProcSnapshot
        { snTime     = tMono
        , snWall     = tWall
        , snTicks    = procClockTicks
        , snShellPid = shellPid
        , snFgPgid   = fgPgid
        , snProcs    = []
        , snMemTotal = 0
        , snCpus     = cpus
        }
    else do
      !memTotal <- readMemTotal
      !cpus     <- readCpus
      !procs    <- if forceScan
                     then walkProcScan shellPid
                     else walkFastOrFallback shellPid
      pure ProcSnapshot
        { snTime     = tMono
        , snWall     = tWall
        , snTicks    = procClockTicks
        , snShellPid = shellPid
        , snFgPgid   = fgPgid
        , snProcs    = procs
        , snMemTotal = memTotal
        , snCpus     = cpus
        }

------------------------------------------------------------------------------
-- Tree walkers

walkFastOrFallback :: Int -> IO [ProcSample]
walkFastOrFallback shellPid = do
  mRootStat <- readStatFile shellPid
  case mRootStat of
    Nothing -> pure []
    Just rootStat -> do
      mRootChildren <- readChildrenFiles shellPid
      case mRootChildren of
        Just rootKids -> do
          !rootSample <- enrichSample rootStat
          let !vis0 = IS.singleton shellPid
          (_, _, revRest) <- walkChildren vis0 1 1 rootKids [rootSample]
          pure (reverse revRest)
        Nothing -> do
          -- If the root process is still alive, children files are unsupported;
          -- fall back to a full /proc scan.
          alive <- doesFileExist ("/proc/" ++ show shellPid ++ "/stat")
          if alive
            then walkProcScan shellPid
            else pure []
  where
    walkChildren
      :: IS.IntSet -> Int -> Int -> [Int] -> [ProcSample]
      -> IO (IS.IntSet, Int, [ProcSample])
    walkChildren !vis !cnt !depth kids !acc
      | depth > maxTreeDepth || cnt >= maxTreeProcs = pure (vis, cnt, acc)
      | otherwise = go kids vis cnt acc
      where
        go [] !v !c !a = pure (v, c, a)
        go (p : ps) !v !c !a
          | c >= maxTreeProcs = pure (v, c, a)
          | IS.member p v     = go ps v c a
          | otherwise = do
              mStat <- readStatFile p
              case mStat of
                Nothing -> go ps v c a  -- vanished process: skip silently
                Just st -> do
                  !sample <- enrichSample st
                  let !v1 = IS.insert p v
                      !c1 = c + 1
                      !a1 = sample : a
                  mKids <- readChildrenFiles p
                  let kids' = maybe [] id mKids
                  (v2, c2, a2) <- walkChildren v1 c1 (depth + 1) kids' a1
                  go ps v2 c2 a2

walkProcScan :: Int -> IO [ProcSample]
walkProcScan shellPid = do
  rEntries <- try (listDirectory "/proc") :: IO (Either IOException [FilePath])
  case rEntries of
    Left _ -> pure []
    Right entries -> do
      let pids = [p | e <- entries, not (null e), all isDigit e, Just p <- [parsePositiveString e]]
      (statMap, childMap) <- buildMaps pids IM.empty IM.empty
      case IM.lookup shellPid statMap of
        Nothing -> pure []
        Just _  -> do
          let order = collectOrder statMap childMap shellPid
          enrichAll order []
  where
    buildMaps
      :: [Int] -> IM.IntMap ProcSample -> IM.IntMap [Int]
      -> IO (IM.IntMap ProcSample, IM.IntMap [Int])
    buildMaps [] !sm !cm = pure (sm, cm)
    buildMaps (p : ps) !sm !cm = do
      mStat <- readStatFile p
      case mStat of
        Nothing -> buildMaps ps sm cm
        Just st ->
          let !sm' = IM.insert p st sm
              !cm' = IM.insertWith (++) (psPpid st) [p] cm
          in buildMaps ps sm' cm'

    collectOrder :: IM.IntMap ProcSample -> IM.IntMap [Int] -> Int -> [ProcSample]
    collectOrder sm cm root =
      let (_, _, revAcc) = dfs 0 IS.empty 0 [root] []
      in reverse revAcc
      where
        dfs !_depth !vis !cnt [] !acc = (vis, cnt, acc)
        dfs !depth !vis !cnt (p : ps) !acc
          | depth > maxTreeDepth || cnt >= maxTreeProcs = (vis, cnt, acc)
          | IS.member p vis = dfs depth vis cnt ps acc
          | otherwise = case IM.lookup p sm of
              Nothing -> dfs depth vis cnt ps acc
              Just st ->
                let !vis1 = IS.insert p vis
                    !cnt1 = cnt + 1
                    !acc1 = st : acc
                    kids  = maybe [] reverse (IM.lookup p cm)
                    (vis2, cnt2, acc2) = dfs (depth + 1) vis1 cnt1 kids acc1
                in dfs depth vis2 cnt2 ps acc2

    enrichAll :: [ProcSample] -> [ProcSample] -> IO [ProcSample]
    enrichAll [] !acc = pure (reverse acc)
    enrichAll (st : rest) !acc = do
      !s <- enrichSample st
      enrichAll rest (s : acc)

------------------------------------------------------------------------------
-- Per-process file readers

readFileStrictMaybe :: FilePath -> IO (Maybe BS.ByteString)
readFileStrictMaybe path = do
  r <- try (BS.readFile path) :: IO (Either IOException BS.ByteString)
  pure $ case r of
    Left _   -> Nothing
    Right bs -> Just bs

-- | At most the first @n@ bytes of a file.
readFilePrefixMaybe :: Int -> FilePath -> IO (Maybe BS.ByteString)
readFilePrefixMaybe n path = do
  r <- try (withBinaryFile path ReadMode (`BS.hGet` n)) :: IO (Either IOException BS.ByteString)
  pure (either (const Nothing) Just r)

readStatFile :: Int -> IO (Maybe ProcSample)
readStatFile pid = do
  mbs <- readFileStrictMaybe ("/proc/" ++ show pid ++ "/stat")
  pure (mbs >>= parseStat)

-- | Read @status@, @io@ and @cmdline@ for a process whose @stat@ was already
-- parsed. Any unreadable file leaves the corresponding fields at their
-- defaults.
enrichSample :: ProcSample -> IO ProcSample
enrichSample s0 = do
  let base = "/proc/" ++ show (psPid s0)
  mStatus  <- readFileStrictMaybe (base ++ "/status")
  mIo      <- readFileStrictMaybe (base ++ "/io")
  mCmdline <- readFilePrefixMaybe maxCmdlineBytes (base ++ "/cmdline")
  let !s1 = maybe s0 (`parseStatus` s0) mStatus
      !s2 = maybe s1 (`parseIo` s1) mIo
      !cmd = formatCmdline (psComm s2) mCmdline
  pure s2 { psCmdline = cmd }

formatCmdline :: Text -> Maybe BS.ByteString -> Text
formatCmdline comm Nothing = "[" <> comm <> "]"
formatCmdline comm (Just raw) =
  let !bounded = BS.take (maxCmdlineChars * 4) raw
      !trimmed = BS.dropWhileEnd (== 0) bounded
  in if BS.null trimmed
       then "[" <> comm <> "]"
       else
         let !spaced = BS.map (\b -> if b == 0 then 0x20 else b) trimmed
             !dec    = TE.decodeUtf8With TEE.lenientDecode spaced
         in T.copy (T.take maxCmdlineChars dec)

-- | Read @\/proc\/\<pid\>\/task\/\<tid\>\/children@ across all threads of
-- @pid@. Returns @Nothing@ if no @children@ file could be read (e.g. kernel
-- lacks @CONFIG_PROC_CHILDREN@ or process vanished).
readChildrenFiles :: Int -> IO (Maybe [Int])
readChildrenFiles pid = do
  let taskDir = "/proc/" ++ show pid ++ "/task"
  rTids <- try (listDirectory taskDir) :: IO (Either IOException [FilePath])
  case rTids of
    Left _     -> pure Nothing
    Right tids -> go (take maxTaskThreads tids) False []
  where
    go [] !anyOk !acc = pure $ if anyOk then Just (reverse acc) else Nothing
    go (tid : rest) !anyOk !acc = do
      mbs <- readFileStrictMaybe ("/proc/" ++ show pid ++ "/task/" ++ tid ++ "/children")
      case mbs of
        Nothing -> go rest anyOk acc
        Just bs ->
          let !acc' = parsePidList bs acc
          in go rest True acc'

parsePidList :: BS.ByteString -> [Int] -> [Int]
parsePidList bs0 acc0 = go bs0 acc0
  where
    go !bs !acc =
      let !bs1 = dropAsciiSpaces bs
      in if BS.null bs1
           then acc
           else case BS8.readInt bs1 of
                  Nothing        -> acc
                  Just (p, rest) -> go rest (p : acc)

------------------------------------------------------------------------------
-- System-wide counters (/proc/meminfo, /proc/stat)

readMemTotal :: IO Int
readMemTotal = do
  mbs <- readFileStrictMaybe "/proc/meminfo"
  pure $ case mbs of
    Nothing -> 0
    Just bs -> findMemTotal bs

findMemTotal :: BS.ByteString -> Int
findMemTotal = go
  where
    go !bs
      | BS.null bs = 0
      | otherwise =
          let !(line, rest) = nextLine bs
          in case BS.stripPrefix "MemTotal:" line of
               Just v | Just kb <- parseLeadingInt v -> kb * 1024
               _ -> go rest

readCpus :: IO Int
readCpus = do
  mbs <- readFileStrictMaybe "/proc/stat"
  case mbs of
    Just bs ->
      let !n = countCpuLines bs
      in if n > 0 then pure n else max 1 <$> getNumProcessors
    Nothing -> max 1 <$> getNumProcessors

countCpuLines :: BS.ByteString -> Int
countCpuLines = go 0
  where
    go !acc !bs
      | BS.null bs = acc
      | otherwise =
          let !(line, rest) = nextLine bs
          in case BS.stripPrefix "cpu" line of
               Nothing -> acc
               Just suffix ->
                 case BS.uncons suffix of
                   Just (b, _) | b >= 0x30 && b <= 0x39 -> go (acc + 1) rest
                   _ -> go acc rest

------------------------------------------------------------------------------
-- Small strict ByteString helpers

isAsciiSpace :: Word8 -> Bool
isAsciiSpace b = b == 0x20 || b == 0x09 || b == 0x0d || b == 0x0a

dropAsciiSpaces :: BS.ByteString -> BS.ByteString
dropAsciiSpaces = BS.dropWhile isAsciiSpace

stripSpaces :: BS.ByteString -> BS.ByteString
stripSpaces = BS.dropWhileEnd isAsciiSpace . dropAsciiSpaces

parseExactInt :: BS.ByteString -> Maybe Int
parseExactInt bs = case BS8.readInt bs of
  Just (n, remBs) | BS.null remBs -> Just n
  _ -> Nothing

parseLeadingInt :: BS.ByteString -> Maybe Int
parseLeadingInt bs = case BS8.readInt (dropAsciiSpaces bs) of
  Just (n, _) -> Just n
  Nothing     -> Nothing

parsePositiveString :: String -> Maybe Int
parsePositiveString s = go 0 s
  where
    go !acc [] = Just acc
    go !acc (c : cs)
      | c >= '0' && c <= '9' = go (acc * 10 + (fromEnum c - fromEnum '0')) cs
      | otherwise = Nothing

nextLine :: BS.ByteString -> (BS.ByteString, BS.ByteString)
nextLine bs = case BS.elemIndex 0x0a bs of
  Nothing -> (stripCR bs, BS.empty)
  Just i  -> (stripCR (BS.take i bs), BS.drop (i + 1) bs)
  where
    stripCR l
      | not (BS.null l) && BS.last l == 0x0d = BS.init l
      | otherwise = l

foldLines :: (a -> BS.ByteString -> a) -> a -> BS.ByteString -> a
foldLines f = go
  where
    go !acc !bs
      | BS.null bs = acc
      | otherwise =
          let !(line, rest) = nextLine bs
              !acc' = f acc line
          in go acc' rest
