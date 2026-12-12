-- Compile only for differential testing. Each line is one physical key as
-- space-separated bytes. Blank lines begin an independent editing session.
module Main where
import Cmedit.Editor
import Cmedit.Input
import Cmedit.TextBuffer
import Cmedit.Types
import Control.Monad (foldM, void)
import qualified Data.ByteString as BS
import qualified Data.Text as T
import Data.IORef
import Data.Char (ord)
import Data.List (intercalate)
import Data.Word (Word8)

parse :: [Word8] -> IO Key
parse bytes = do
  ref <- newIORef (BS.pack bytes)
  let pop = atomicModifyIORef' ref $ \s -> case BS.uncons s of
        Just (c,r) -> (r,Just c)
        Nothing -> (s,Nothing)
      chunk = atomicModifyIORef' ref (\b -> (BS.empty,b))
  nextKey (ByteSource pop (const pop) chunk (\s -> modifyIORef' ref (s <>)))

initial :: Editor
initial = newEditor (40,120) defaultConfig

step :: Editor -> String -> IO Editor
step _ "" = pure initial
step ed line = do
  key <- parse (map read (words line))
  let e = fst (update key ed)
      Pos l c = edCursor e
      anchor = case edSelAnchor e of
          Just (Pos y x) | (y,x) /= (l,c) -> [y,x]
          _ -> [-1,-1]
      nums = [l,c] ++ anchor ++ [fromEnum (edModified e), fromEnum (edOverwrite e),
             length (edUndo e),length (edRedo e),edDesiredCol e]
      encode = intercalate "," . map (show . ord) . T.unpack
  putStrLn $ unwords (map show nums) ++ "|" ++ encode (bufferToText LF False (edBuffer e))
  pure e

main :: IO ()
main = getContents >>= void . foldM step initial . lines
