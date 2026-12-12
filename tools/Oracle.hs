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
import Data.Char (ord, chr)
import qualified Cmedit.Csv as C
import Data.Foldable (toList)
import System.Environment (getArgs)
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
  putStrLn $ unwords (map show nums) ++ "|" ++ encode (bufferToText LF False (edBuffer e)) ++ "|" ++ encode (edClipboard e)
  pure e

main :: IO ()
main = do
  args <- getArgs
  input <- getContents
  case args of
    ["csv"] -> mapM_ (putStrLn . csv) (lines input)
    _ -> void (foldM step initial (lines input))

-- All fields and dimensions, including ragged records. LF, CR and CRLF are
-- normalized just as they are for the text buffer on file load.
csv :: String -> String
csv wire = case map (chr . read) (words wire) of
  [] -> ""
  delim:source ->
    let body = T.replace "\r" "\n" (T.replace "\r\n" "\n" (T.pack source))
        view = C.mkCsvView delim body
        field = intercalate "," . map (show . ord) . T.unpack
        row r v = show (C.rowLineCount view r) ++ ":" ++ intercalate ";" (map field (C.rowToList v))
    in intercalate "," (map show (C.columnWidths view)) ++ "|" ++
       intercalate "|" (zipWith row [0..] (toList (C.csvRows view)))
