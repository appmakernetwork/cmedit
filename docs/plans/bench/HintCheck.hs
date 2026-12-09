-- | Hinting oracle check (plan 0048): print the hinted y of every outline
-- point of every glyph at one size, in 26.6, in the format of the FreeType
-- helper (@gid n y0 y1 ...@, or @gid none@ for a glyph drawn unhinted),
-- so a script can diff the two.
--
-- > ghc -O1 -isrc -iplatform/posix -outputdir ~/.cache/cmedit-work/hint/o docs/plans/bench/HintCheck.hs -o ~/.cache/cmedit-work/hint/hintcheck
-- > hintcheck FONT PPEM [G0 G1]
module Main (main) where

import qualified Data.ByteString as BS
import System.Environment (getArgs)
import System.Exit (exitFailure)

import Cmedit.FontHint (HintTables(..), mkHinter, hintSize)
import Cmedit.FontTT (sfntHintTables)
import Cmedit.FontCore (u16)

main :: IO ()
main = do
  args <- getArgs
  case args of
    (path : ppemS : rest) -> do
      bs <- BS.readFile path
      case sfntHintTables 0 bs of
        Left e -> putStrLn e >> exitFailure
        Right t -> do
          let ppem = read ppemS :: Double
              s = ppem / fromIntegral (htUpem t)
              numG = u16 (htMaxp t) 4
              (g0, g1) = case rest of
                [a, b] -> (read a, read b)
                _ -> (0, numG - 1)
          case mkHinter t >>= \h -> hintSize h s s of
            Nothing -> putStrLn "unhinted"
            Just f -> mapM_ (\g -> putStrLn (unwords (show g : case f g of
                Nothing -> ["none"]
                Just cs -> let ys = [ round (y * 64 * s) :: Int | c <- cs, (_, y, _) <- c ]
                           in show (length ys) : map show ys))) [g0 .. g1]
    _ -> putStrLn "usage: hintcheck FONT PPEM [G0 G1]" >> exitFailure
