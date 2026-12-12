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
import qualified Cmedit.Lint as L
import qualified Cmedit.Link as Link
import qualified Cmedit.TermCouple as K
import qualified Cmedit.VtScreen as V
import qualified Cmedit.TermTypes as M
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
    ["links"] -> mapM_ (putStrLn . linkRecords) (lines input)
    ["lint"] -> mapM_ (putStrLn . lint) (lines input)
    ["vt"] -> mapM_ (putStrLn . terminal) (lines input)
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

terminal :: String -> String
terminal wire = case map read (words wire) of
  r:c:bytes ->
    let (v,events)=V.feed (BS.pack (map fromIntegral bytes)) (V.newVtScreen 100 r c)
        (y,x) = maybe (-1,-1) id (V.vtCursor v)
        m=V.vtModes v
        state=[y,x,V.vtScrollbackLen v,V.vtFirstAbs v,fromEnum (V.vtAltActive v),
               fromEnum (M.vmBracketedPaste m),fromEnum (M.vmAppCursor m),fromEnum (M.vmFocusEvents m),
               M.vmKittyFlags m]
        output = T.intercalate "\n" (V.vtScreenText v)
        replies = BS.unpack (BS.concat [ b | M.VtReply b <- events ])
    in unwords (map show state) ++ "|" ++ intercalate "," (map (show . ord) (T.unpack output)) ++ "|" ++ intercalate "," (map show replies)
  _ -> ""

lint :: String -> String
lint wire = case map read (words wire) of
  tool:source ->
    let msg = T.pack (map chr source)
        levels L.SevError = "0"
        levels L.SevWarning = "1"
        levels L.SevInfo = "2"
        enc = intercalate "," . map (show . ord)
        entry path l c level code s = intercalate ":" [enc path,show l,show c,levels level,enc (T.unpack code),enc (T.unpack s)]
        lints = [L.LRuff, L.LFlake8, L.LEslint, L.LStylelint, L.LPyright, L.LShellcheck]
    in intercalate "|" $ if tool == 6
       then [entry (K.tePath d) (K.teLine d) (K.teCol d) (K.teSev d) "" (K.teMsg d) | d <- K.parseErrors msg]
       else [entry "" (L.dgLine d) (L.dgCol d) (L.dgSev d) (L.dgCode d) (L.dgMsg d) | d <- L.parseLintOutput (lints !! tool) "" msg]
  _ -> ""


-- Check both paths and URLs, including Unicode scalar offsets, percent
-- encoding and the ID used to group links in separate OSC 8 spans.
linkRecords :: String -> String
linkRecords line =
  let raw = map (chr . read) (words line)
      target uri = Link.linkIdOf uri ++ ":" ++ T.unpack uri
      path = maybe "" target (Link.filePathUri raw)
      spanText (a,b,u) = show a ++ ":" ++ show b ++ ":" ++ target u
  in intercalate "|" (path : map spanText (Link.urlSpans (T.pack raw)))
