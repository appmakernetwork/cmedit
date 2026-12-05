-- STUB (plan 0046): replaced by the leaf package at merge.
{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | A stand-in for the pseudo-terminal API that package PTY adds to
-- "Cmedit.Term" (same names and types as the contract), so the panel can be
-- driven before that package lands. It runs the shell under util-linux
-- @script@, which owns a real pty, over plain pipes: the shell gets line
-- editing and echo, but there is no resize, no process group and no
-- foreground query. At the merge every caller's import switches to
-- "Cmedit.Term" and this file is deleted.
module Cmedit.PtyShim
  ( Pty
  , ptySupported
  , ptySpawn
  , ptyRead
  , ptyWrite
  , ptyResize
  , ptyPid
  , ptyForeground
  , ptySignal
  , ptyReap
  , ptyClose
  ) where

import Control.Concurrent (threadDelay)
import Control.Exception (SomeException, try)
import qualified Data.ByteString as BS
import System.Exit (ExitCode(..))
import System.IO (BufferMode(..), Handle, hClose, hFlush, hSetBinaryMode, hSetBuffering)
import System.Info (os)
import System.Process

import Cmedit.TermTypes

data Pty = Pty
  { pIn   :: !Handle
  , pOut  :: !Handle
  , pProc :: !ProcessHandle
  , pPid  :: !Int
  }

ptySupported :: Bool
ptySupported = os /= "mingw32"

ptySpawn :: FilePath -> [String] -> [(String, String)] -> FilePath -> (Int, Int)
         -> IO (Either String Pty)
ptySpawn prog args env dir (rows, cols) = do
  r <- try $ do
    let cmd = "stty rows " ++ show rows ++ " cols " ++ show cols ++ " 2>/dev/null; exec "
              ++ unwords (map quote (prog : args))
    (rOut, wOut) <- createPipe
    (Just hin, _, _, ph) <- createProcess (proc "script" ["-qfec", cmd, "/dev/null"])
      { cwd = Just dir, env = Just env, std_in = CreatePipe
      , std_out = UseHandle wOut, std_err = UseHandle wOut }
    mapM_ (\h -> hSetBinaryMode h True >> hSetBuffering h NoBuffering) [hin, rOut]
    pid <- getPid ph
    pure (Pty hin rOut ph (maybe 0 fromIntegral pid))
  pure (either (\e -> Left (show (e :: SomeException))) Right r)
  where
    quote s = "'" ++ concatMap (\c -> if c == '\'' then "'\\''" else [c]) s ++ "'"

ptyRead :: Pty -> IO BS.ByteString
ptyRead p = either (const BS.empty) id <$> (try (BS.hGetSome (pOut p) 65536) :: IO (Either SomeException BS.ByteString))

ptyWrite :: Pty -> BS.ByteString -> IO ()
ptyWrite p bs = () <$ (try (BS.hPut (pIn p) bs >> hFlush (pIn p)) :: IO (Either SomeException ()))

ptyResize :: Pty -> (Int, Int) -> IO ()
ptyResize _ _ = pure ()

ptyPid :: Pty -> Int
ptyPid = pPid

ptyForeground :: Pty -> IO (Maybe Int)
ptyForeground _ = pure Nothing

ptySignal :: Pty -> PtySignal -> IO ()
ptySignal p s = case s of
  PSInt  -> ptyWrite p "\x03"
  PSQuit -> ptyWrite p "\x1c"
  PSStop -> ptyWrite p "\x1a"
  PSCont -> pure ()
  _      -> () <$ (try (terminateProcess (pProc p)) :: IO (Either SomeException ()))

ptyReap :: Pty -> IO (Maybe Int)
ptyReap p = do
  r <- try (getProcessExitCode (pProc p)) :: IO (Either SomeException (Maybe ExitCode))
  pure $ case r of
    Right (Just ExitSuccess)     -> Just 0
    Right (Just (ExitFailure n)) -> Just (if n < 0 then 128 - n else n)
    _                            -> Nothing

ptyClose :: Pty -> IO ()
ptyClose p = do
  _ <- try (hClose (pIn p)) :: IO (Either SomeException ())
  _ <- try (terminateProcess (pProc p)) :: IO (Either SomeException ())
  let wait n = do
        r <- ptyReap p
        case r of
          Just _ -> pure ()
          Nothing | n > (0 :: Int) -> threadDelay 50000 >> wait (n - 1)
                  | otherwise -> pure ()
  wait 10
