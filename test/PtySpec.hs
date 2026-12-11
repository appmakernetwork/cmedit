{-# LANGUAGE OverloadedStrings #-}
-- | Integration and unit tests for the PTY layer ("Cmedit.Term" PTY + control
-- socket) and Linux process sampling ("Cmedit.ProcStat").
--
-- Spec.hs calls 'ptySpec' with its own @check@.
module PtySpec (ptySpec) where

import Control.Concurrent (forkIO, newEmptyMVar, putMVar, takeMVar, threadDelay)
import Control.Exception (bracket, finally)
import Data.Bits ((.&.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Builder as BSB
import qualified Data.ByteString.Char8 as BS8
import qualified Data.ByteString.Lazy as BL
import Data.List (any)
import Data.Maybe (isJust)
import qualified Data.Text as T
import System.Directory
  ( createDirectoryIfMissing, doesDirectoryExist, doesPathExist
  , getTemporaryDirectory, removeDirectoryRecursive, removeFile )
import System.FilePath ((</>))
import System.IO (hClose)
import System.Posix.Files (fileMode, getFileStatus, setFileMode)
import System.Posix.Process (getProcessID)
import System.Timeout (timeout)

import Cmedit.ProcStat (parseIo, parseStat, parseStatus, sampleTree, sampleTreeScan)
import Cmedit.Term
import Cmedit.TermTypes

ptySpec :: (String -> Bool -> IO ()) -> IO ()
ptySpec check = do
  procStatPureTests check
  check "pty: ptySupported is True on POSIX" ptySupported
  check "pty: procClockTicks > 0" (procClockTicks > 0)
  spawnMissingTest check
  helloExitTest check
  sizeResizeTest check
  ttyDeviceTest check
  foregroundAndSignalTest check
  closeLeavesNoProcessTest check
  closeWakesBlockedReadTest check
  killSignalExitStatusTest check
  largeWriteRoundTripTest check
  flood4MbTest check
  ctlSocketTest check
  sampleTreeLiveTest check

baseEnv :: [(String, String)]
baseEnv =
  [ ("PATH", "/usr/local/bin:/usr/bin:/bin")
  , ("TERM", "xterm-256color")
  , ("HOME", "/tmp")
  , ("PS1", "$ ")
  ]

readAllUntilEof :: Pty -> IO BS.ByteString
readAllUntilEof p = go mempty
  where
    go !acc = do
      chunk <- ptyRead p
      if BS.null chunk
        then pure (BL.toStrict (BSB.toLazyByteString acc))
        else go (acc <> BSB.byteString chunk)

readUntilContains :: Int -> BS.ByteString -> Pty -> IO (Maybe BS.ByteString)
readUntilContains timeoutUs needle p = timeout timeoutUs (go BS.empty)
  where
    go !acc
      | needle `BS.isInfixOf` acc = pure acc
      | otherwise = do
          chunk <- ptyRead p
          if BS.null chunk
            then pure acc
            else go (acc <> chunk)

waitUntil :: Int -> IO Bool -> IO Bool
waitUntil maxMs cond = go (maxMs `div` 20)
  where
    go 0 = cond
    go n = do
      ok <- cond
      if ok
        then pure True
        else threadDelay 20000 >> go (n - 1)

waitReapStatus :: Pty -> Int -> IO (Maybe Int)
waitReapStatus p maxMs = go (maxMs `div` 10)
  where
    go 0 = ptyReap p
    go n = do
      r <- ptyReap p
      case r of
        Just _  -> pure r
        Nothing -> threadDelay 10000 >> go (n - 1)

spawnMissingTest :: (String -> Bool -> IO ()) -> IO ()
spawnMissingTest check = do
  r <- ptySpawn "/nonexistent/cmedit-no-such-binary-99999" [] baseEnv "/tmp" (24, 80)
  check "pty: spawn of missing executable returns Left" $ case r of
    Left _  -> True
    Right p -> False `seq` p `seq` False

helloExitTest :: (String -> Bool -> IO ()) -> IO ()
helloExitTest check = do
  r <- ptySpawn "/bin/sh" ["-c", "printf hello; exit 3"] baseEnv "/tmp" (24, 80)
  case r of
    Left err -> check ("pty: spawn hello failed: " ++ err) False
    Right p -> flip finally (ptyClose p) $ do
      mOut <- timeout 2000000 (readAllUntilEof p)
      check "pty: hello output received until EOF" (mOut == Just "hello")
      st1 <- waitReapStatus p 1000
      st2 <- ptyReap p
      check "pty: exit code 3 reaped" (st1 == Just 3)
      check "pty: ptyReap is idempotent (cached)" (st2 == Just 3)
      ptyClose p
      ptyClose p
      check "pty: ptyClose is idempotent" True

sizeResizeTest :: (String -> Bool -> IO ()) -> IO ()
sizeResizeTest check = do
  r <- ptySpawn "/bin/sh" [] baseEnv "/tmp" (30, 100)
  case r of
    Left err -> check ("pty: spawn sh for size failed: " ++ err) False
    Right p -> flip finally (ptyClose p) $ do
      ptyWrite p "stty size\n"
      m1 <- readUntilContains 2000000 "30 100" p
      check "pty: initial stty size is 30 100" (maybe False ("30 100" `BS.isInfixOf`) m1)
      ptyResize p (42, 132) (1320, 840)
      ptyWrite p "stty size\n"
      m2 <- readUntilContains 2000000 "42 132" p
      check "pty: resized stty size is 42 132" (maybe False ("42 132" `BS.isInfixOf`) m2)
      -- the pixel size rides along (programs that draw pictures read it)
      ptyWrite p "python3 -c 'import fcntl,termios,struct;print(\"px=%d,%d\" % struct.unpack(\"HHHH\",fcntl.ioctl(0,termios.TIOCGWINSZ,bytes(8)))[2:])' 2>/dev/null || echo px=none\n"
      m3 <- readUntilContains 4000000 "px=1320,840" p
      check "pty: resized pixel size is 1320 x 840" (maybe False ("px=1320,840" `BS.isInfixOf`) m3)

ttyDeviceTest :: (String -> Bool -> IO ()) -> IO ()
ttyDeviceTest check = do
  r <- ptySpawn "/bin/sh" ["-c", "tty"] baseEnv "/tmp" (24, 80)
  case r of
    Left err -> check ("pty: spawn tty failed: " ++ err) False
    Right p -> flip finally (ptyClose p) $ do
      mOut <- timeout 2000000 (readAllUntilEof p)
      check "pty: tty reports /dev/pts/*" (maybe False ("/dev/pts/" `BS.isInfixOf`) mOut)

foregroundAndSignalTest :: (String -> Bool -> IO ()) -> IO ()
foregroundAndSignalTest check = do
  r <- ptySpawn "/bin/sh" ["-i"] baseEnv "/tmp" (24, 80)
  case r of
    Left err -> check ("pty: spawn sh -i failed: " ++ err) False
    Right p -> flip finally (ptyClose p) $ do
      -- Drain PTY output in the background so interactive echo never stalls.
      _ <- forkIO $ let drain = do bs <- ptyRead p; if BS.null bs then pure () else drain
                    in drain
      let shPid = ptyPid p
      -- Wait for interactive shell to take foreground.
      _ <- waitUntil 1000 $ (== Just shPid) <$> ptyForeground p
      -- Run `sleep 1`: foreground group should leave the shell's pgid.
      ptyWrite p "sleep 1\n"
      fgChanged <- waitUntil 1000 $ do
        mfg <- ptyForeground p
        pure $ case mfg of
          Just fg -> fg /= shPid
          Nothing -> False
      check "pty: ptyForeground changes while sleep runs in sh -i" fgChanged
      -- Interrupt it, then run `sleep 30` and verify PSInt kills it fast.
      ptySignal p PSInt
      fgBack1 <- waitUntil 1500 $ (== Just shPid) <$> ptyForeground p
      check "pty: foreground returns to shell after PSInt (sleep 1)" fgBack1
      ptyWrite p "sleep 30\n"
      fg30 <- waitUntil 1000 $ do
        mfg <- ptyForeground p
        pure $ case mfg of
          Just fg -> fg /= shPid
          Nothing -> False
      check "pty: sleep 30 enters foreground" fg30
      ptySignal p PSInt
      fgBack2 <- waitUntil 1500 $ (== Just shPid) <$> ptyForeground p
      check "pty: ptySignal PSInt kills foreground sleep 30" fgBack2

closeLeavesNoProcessTest :: (String -> Bool -> IO ()) -> IO ()
closeLeavesNoProcessTest check = do
  r <- ptySpawn "/bin/sh" ["-c", "sleep 100"] baseEnv "/tmp" (24, 80)
  case r of
    Left err -> check ("pty: spawn sleep 100 failed: " ++ err) False
    Right p -> do
      let shPid = ptyPid p
      -- Wait until sleep child appears in /proc so we can track its PID too.
      foundChild <- waitUntil 1000 $ do
        snap <- sampleTree shPid Nothing
        pure (any (\s -> psPid s /= shPid && psComm s == "sleep") (snProcs snap))
      snapBefore <- sampleTree shPid Nothing
      let trackedPids = shPid : [psPid s | s <- snProcs snapBefore, psPid s /= shPid]
      ptyClose p
      -- Allow brief kernel tear-down of killed descendant.
      gone <- waitUntil 1000 $ do
        ex <- mapM (\pid -> doesDirectoryExist ("/proc/" ++ show pid)) trackedPids
        pure (not (or ex))
      check "pty: sleep 100 child was visible before ptyClose" foundChild
      check "pty: ptyClose leaves no shell or sleep 100 process in /proc" gone

flood4MbTest :: (String -> Bool -> IO ()) -> IO ()
flood4MbTest check = do
  tmp <- getTemporaryDirectory
  myPid <- getProcessID
  let dataFile = tmp </> ("cmedit-pty-4mb-" ++ show myPid ++ ".dat")
      -- 4 MiB of deterministic ASCII (no newlines/control bytes, though raw mode is also set).
      block = BS8.replicate 4096 'X'
      totalBytes = 4 * 1024 * 1024 :: Int
      payload = BS.concat (replicate (totalBytes `div` 4096) block)
  BS.writeFile dataFile payload
  flip finally (removeFile dataFile) $ do
    r <- ptySpawn "/bin/sh" ["-c", "stty raw -echo; cat \"$1\"", "sh", dataFile] baseEnv "/tmp" (24, 80)
    case r of
      Left err -> check ("pty: spawn 4MB cat failed: " ++ err) False
      Right p -> flip finally (ptyClose p) $ do
        -- Slow reader: pause 200 us every 16 chunks to exercise kernel backpressure.
        let loop !chunks !acc = do
              bs <- ptyRead p
              if BS.null bs
                then pure (BL.toStrict (BSB.toLazyByteString acc))
                else do
                  if (chunks `mod` 16) == 0 then threadDelay 200 else pure ()
                  loop (chunks + 1 :: Int) (acc <> BSB.byteString bs)
        mOut <- timeout 4000000 (loop 0 mempty)
        check "pty: 4 MB cat arrives complete with slow reader"
          (case mOut of
             Just bs -> BS.length bs == totalBytes && bs == payload
             Nothing -> False)

ctlSocketTest :: (String -> Bool -> IO ()) -> IO ()
ctlSocketTest check = do
  tmp <- getTemporaryDirectory
  myPid <- getProcessID
  let dir = tmp </> ("cmedit-ctl-test-" ++ show myPid)
      sockPath = dir </> "ctl.sock"
  createDirectoryIfMissing True dir
  setFileMode dir 0o700
  flip finally (removeDirectoryRecursive dir) $ do
    rListen <- ctlListen sockPath
    case rListen of
      Left err -> check ("ctl: ctlListen failed: " ++ err) False
      Right srv -> flip finally (ctlCloseServer srv) $ do
        st <- getFileStatus sockPath
        let perms = fileMode st .&. 0o777
        check "ctl: socket file mode is 0600" (perms == 0o600)

        -- Bidirectional byte exchange across threads.
        srvDone <- newEmptyMVar
        _ <- forkIO $ do
          h <- ctlAccept srv
          flip finally (hClose h) $ do
            msg <- BS.hGet h 16
            BS.hPut h ("pong:" <> msg)
            putMVar srvDone msg

        rConn <- ctlConnect sockPath
        case rConn of
          Left err -> check ("ctl: ctlConnect failed: " ++ err) False
          Right ch -> flip finally (hClose ch) $ do
            BS.hPut ch "ping-from-client"
            mReply <- timeout 2000000 (BS.hGet ch 21)
            mGot <- timeout 2000000 (takeMVar srvDone)
            check "ctl: server received client bytes" (mGot == Just "ping-from-client")
            check "ctl: client received server reply" (mReply == Just "pong:ping-from-client")

        -- Live socket must not be overwritten (probe connect must see live server).
        rDup <- ctlListen sockPath
        check "ctl: ctlListen refuses live socket" $ case rDup of
          Left _   -> True
          Right s2 -> False `seq` s2 `seq` False

        ctlCloseServer srv
        ctlCloseServer srv   -- idempotent
        existsAfter <- doesPathExist sockPath
        check "ctl: ctlCloseServer unlinks socket file" (not existsAfter)

        rMissing <- ctlConnect sockPath
        check "ctl: ctlConnect to missing socket returns Left" $ case rMissing of
          Left _  -> True
          Right _ -> False

        -- Must not unlink or overwrite an existing regular file.
        let regFile = dir </> "regular.txt"
        BS.writeFile regFile "keep-me"
        rReg <- ctlListen regFile
        stillThere <- doesPathExist regFile
        check "ctl: ctlListen refuses existing regular file without unlinking it" $
          (case rReg of Left _ -> True; Right _ -> False) && stillThere

procStatPureTests :: (String -> Bool -> IO ()) -> IO ()
procStatPureTests check = do
  -- comm with spaces, ')' and '('
  let rawStat = "12345 (a) b (c) S 100 200 100 0 -1 4194304 10 0 0 0 15 25 0 0 20 0 3 0 99999 100000 50 0"
      ms = parseStat rawStat
  check "procstat: parseStat handles comm with spaces and ')'" $ case ms of
    Just s ->
      psPid s == 12345
      && psComm s == "a) b (c"
      && psState s == 'S'
      && psPpid s == 100
      && psPgid s == 200
      && psCpuTicks s == 40
      && psThreads s == 3
      && psStartTicks s == 99999
      && psReadBytes s == -1
      && psWriteBytes s == -1
    Nothing -> False

  check "procstat: parseStat rejects malformed input"
    (parseStat "not-a-stat-line" == Nothing && parseStat "12 (x) S 1 2" == Nothing)

  let rawStatus = "Name:\tsleep\nVmHWM:\t   5678 kB\nVmRSS:\t   1234 kB\nThreads:\t4\n"
      rawIo     = "rchar: 99\nread_bytes: 4096\nwrite_bytes: 8192\ncancelled_write_bytes: 123\n"
  case ms of
    Nothing -> check "procstat: parseStatus/parseIo precondition" False
    Just s0 -> do
      let s1 = parseStatus rawStatus s0
          s2 = parseIo rawIo s1
      check "procstat: parseStatus fills VmRSS, VmHWM (kB->bytes), Threads"
        (psRss s1 == 1234 * 1024 && psHwm s1 == 5678 * 1024 && psThreads s1 == 4)
      check "procstat: parseIo fills read_bytes and write_bytes"
        (psReadBytes s2 == 4096 && psWriteBytes s2 == 8192)

sampleTreeLiveTest :: (String -> Bool -> IO ()) -> IO ()
sampleTreeLiveTest check = do
  r <- ptySpawn "/bin/sh" ["-c", "sleep 5"] baseEnv "/tmp" (24, 80)
  case r of
    Left err -> check ("procstat: spawn sleep 5 failed: " ++ err) False
    Right p -> flip finally (ptyClose p) $ do
      let shPid = ptyPid p
      fg <- ptyForeground p
      _ <- waitUntil 1000 $ do
        sn <- sampleTree shPid fg
        pure (any (\s -> psComm s == "sleep") (snProcs sn))
      snFast <- sampleTree shPid fg
      snScan <- sampleTreeScan shPid fg
      let hasSleep sn = any (\s -> psComm s == "sleep" && psRss s > 0 && "sleep" `T.isInfixOf` psCmdline s) (snProcs sn)
          hasShell sn = any (\s -> psPid s == shPid && psRss s > 0) (snProcs sn)
      check "procstat: sampleTree finds shell and sleep child with sane RSS"
        (hasShell snFast && hasSleep snFast && snMemTotal snFast > 0 && snCpus snFast >= 1 && snTicks snFast == procClockTicks)
      check "procstat: sampleTreeScan fallback finds shell and sleep child"
        (hasShell snScan && hasSleep snScan)
  snMissing <- sampleTree 999999999 Nothing
  check "procstat: sampleTree on missing pid returns empty list" (null (snProcs snMissing))

closeWakesBlockedReadTest :: (String -> Bool -> IO ()) -> IO ()
closeWakesBlockedReadTest check = do
  r <- ptySpawn "/bin/sh" ["-c", "sleep 30"] baseEnv "/tmp" (24, 80)
  case r of
    Left err -> check ("pty: spawn for blocked-read test failed: " ++ err) False
    Right p -> flip finally (ptyClose p) $ do
      done <- newEmptyMVar
      _ <- forkIO $ do
        bs <- ptyRead p
        putMVar done bs
      threadDelay 40000
      ptyClose p
      mRes <- timeout 1000000 (takeMVar done)
      check "pty: ptyClose wakes blocked ptyRead with EOF" (mRes == Just BS.empty)

killSignalExitStatusTest :: (String -> Bool -> IO ()) -> IO ()
killSignalExitStatusTest check = do
  r <- ptySpawn "/bin/sh" ["-c", "exec sleep 30"] baseEnv "/tmp" (24, 80)
  case r of
    Left err -> check ("pty: spawn for PSKill test failed: " ++ err) False
    Right p -> flip finally (ptyClose p) $ do
      threadDelay 30000
      ptySignal p PSKill
      st <- waitReapStatus p 1000
      check "pty: PSKill yields 128 + SIGKILL (137)" (st == Just 137)

largeWriteRoundTripTest :: (String -> Bool -> IO ()) -> IO ()
largeWriteRoundTripTest check = do
  -- The shell says READY once the line discipline is raw and silent; only
  -- then is the payload written (written earlier, canonical mode would
  -- echo it and cut it into lines).
  r <- ptySpawn "/bin/sh" ["-c", "stty raw -echo; printf READY; dd bs=131072 count=1 iflag=fullblock 2>/dev/null"] baseEnv "/tmp" (24, 80)
  case r of
    Left err -> check ("pty: spawn for 128 KiB write failed: " ++ err) False
    Right p -> flip finally (ptyClose p) $ do
      let payload = BS8.replicate 131072 'Z'
          marker = BS8.pack "READY"
      mReady <- readUntilContains 5000000 marker p
      case mReady of
        Just acc | marker `BS.isInfixOf` acc -> do
          -- (anything read past the marker is the start of the echo back)
          let extra = BS.drop (BS.length marker) (snd (BS.breakSubstring marker acc))
          readerDone <- newEmptyMVar
          _ <- forkIO $ do
            bs <- readAllUntilEof p
            putMVar readerDone bs
          ptyWrite p payload
          mGot <- timeout 5000000 (takeMVar readerDone)
          check "pty: 128 KiB ptyWrite arrives intact" (fmap (extra <>) mGot == Just payload)
        _ -> check "pty: 128 KiB ptyWrite arrives intact (the shell never reached raw mode)" False
