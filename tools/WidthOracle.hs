-- Compare the actual character and string width functions on identical input.
module Main where

import qualified Cmedit.Width as W
import Control.Monad (forM_)
import qualified Data.ByteString as BS
import Data.Char (chr)
import qualified Data.Text as T
import Data.Word (Word8)
import System.Environment (getArgs)

-- Eight bytes per Unicode scalar, in scalar order. Keep the working set
-- small even with the complete supplementary planes.
properties :: Char -> [Word8]
properties c = map fromIntegral
  [ W.charWidth c, fromEnum (W.isCombining c), fromEnum (W.isInvisibleFormat c)
  , W.glyphCells 0 c, W.glyphCells 1 c, W.strAdvance 0 c, W.strAdvance 1 c
  , if c == '\t' then 3 else W.cellAdvance 1 c ]

geometry :: String -> String
geometry wire = case map read (words wire) of
  tab:w:cur:target:codes ->
    let s = map chr codes
        t = T.pack s
        (off, pos) = W.inputWindow w cur s
        result = [ W.strCells s, length (W.takeCells w s), length (W.dropCellsEnd w s)
                 , off, pos, W.colToDisplay tab cur t, W.displayToCol tab target t ]
    in unwords (map show (result ++ map snd (W.wrapLine tab w t)))
  _ -> error "bad width input"

main :: IO ()
main = do
  args <- getArgs
  case args of
    ["scalars"] -> forM_ [0,4096..0x10ffff] $ \base ->
      BS.putStr $ BS.pack $ concatMap (properties . chr)
        [n | n <- [base..base+4095], n < 0xd800 || n > 0xdfff]
    [] -> interact (unlines . map geometry . lines)
    _ -> error "expected [scalars]"
