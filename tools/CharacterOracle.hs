-- Binary records for the predicates used in word movement, Find and Regex.
-- Each scalar has two flags followed by two little-endian 24-bit mappings.
module Main where
import Data.Char (chr, ord, isAlphaNum, isAlpha, isUpper, isSpace, toLower, toUpper)
import Data.Bits (shiftR)
import qualified Data.ByteString as BS
import Data.Word (Word8)
import Control.Monad (forM_)

record :: Char -> [Word8]
record c = map fromIntegral ([fromEnum (c == '_' || isAlphaNum c), fromEnum (isSpace c) + 2 * fromEnum (isAlpha c) + 4 * fromEnum (isUpper c)]
                            ++ code (toLower c) ++ code (toUpper c))
  where code x = [ord x, ord x `shiftR` 8, ord x `shiftR` 16]

main :: IO ()
main = forM_ [0,4096..0x10ffff] $ \base ->
  BS.putStr $ BS.pack $ concatMap (record . chr)
    [n | n <- [base..base+4095], n < 0xd800 || n > 0xdfff]
