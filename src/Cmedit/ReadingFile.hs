-- | Best-effort, bounded reader state, independent of session recovery.
module Cmedit.ReadingFile (loadReading, saveReading) where

import Cmedit.ConfigFile (configFilePath)
import qualified Cmedit.Reading as R
import Control.Exception (IOException, catch, onException)
import Control.Monad (when)
import qualified Data.ByteString as BS
import qualified Data.Text.Encoding as TE
import System.Directory (createDirectoryIfMissing, removeFile, renameFile)
import System.FilePath (takeDirectory, replaceFileName)
import System.IO (IOMode(ReadMode), withBinaryFile, openBinaryTempFile, hClose, hFileSize)

limit :: Int
limit = 6 * 1024 * 1024

loadReading :: IO R.Library
loadReading = load `catch` \(_ :: IOException) -> pure R.empty
  where
    load = do
      path <- (\p -> replaceFileName p "reading") <$> configFilePath
      bytes <- withBinaryFile path ReadMode $ \h -> do
        size <- hFileSize h
        if size < 0 || size > fromIntegral limit then pure BS.empty else BS.hGet h (fromIntegral size)
      pure $ if BS.length bytes > limit then R.empty
             else either (const R.empty) R.decode (TE.decodeUtf8' bytes)

saveReading :: R.Library -> IO ()
saveReading lib = ignore $ do
  path <- (\p -> replaceFileName p "reading") <$> configFilePath
  let dir = takeDirectory path
      bytes = TE.encodeUtf8 (R.encode lib)
  when (BS.length bytes <= limit) $ do
    createDirectoryIfMissing True dir
    (tmp,h) <- openBinaryTempFile dir "reading.tmp"
    (BS.hPut h bytes >> hClose h >> renameFile tmp path)
      `onException` (ignore (hClose h) >> ignore (removeFile tmp))
  where ignore act = act `catch` \(_ :: IOException) -> pure ()
