-- Offline exporter. ArtworkSource is the reference Icons module with its
-- name tables and the SVG local to badgeImage exposed in target/ only.
module Main where

import ArtworkSource
import Cmedit.FontFineData
import Cmedit.FontFineStylesData
import Cmedit.FontMonoData
import Cmedit.FontMonoStylesData
import Cmedit.Image (Image(..))
import Cmedit.Svg (SvgEnv(..), defaultSvgEnv, parseSvg)
import Cmedit.VecView (rasterVec, vecDims)
import Control.Monad (forM_)
import Data.Array.Unboxed (elems)
import qualified Data.ByteString as BS
import Data.List (intercalate)
import System.Environment (getArgs)
import System.FilePath ((</>))

name :: IconKind -> String
name = drop 2 . show

catalog :: String
catalog = unlines $
  [ "// Extracted by tools/artwork.py from Cmedit.Icons."
  , "icon_set! {" ]
  ++ map row kinds ++ ["}", ""]
  ++ [ "const " ++ var ++ ": &[&str] = &" ++ show xs ++ ";"
     | (var, xs) <- [("BUILD_NAMES", buildNames), ("LICENSE_NAMES", licenseNames),
                     ("SHELL_RC", shellRc), ("TEXT_NAMES", textNames)] ]
  where
    row k =
      let (glyph, (r, g, b)) = iconCellGlyph k
          exts = [show ext | (ext, t) <- extTable, t == k]
          match [] = ""
          match es = " => " ++ intercalate " | " es
      in "    " ++ name k ++ ", " ++ show (iconLabel k) ++ ", '" ++ [glyph]
         ++ "', " ++ show [r,g,b] ++ match exts ++ ";"

badges :: [(String, Maybe Char)]
badges = [("Inside", Nothing), ("Modified", Just 'M'), ("Staged", Just 'A'),
          ("Untracked", Just 'U'), ("Conflict", Just '!')]

export :: FilePath -> IO ()
export dir = do
  writeFile (dir </> "icons/catalog.rs") catalog
  forM_ kinds $ \k -> BS.writeFile (dir </> "icons" </> name k ++ ".svg") (iconSvg k)
  forM_ badges $ \(key, mc) ->
    BS.writeFile (dir </> "badges" </> key ++ ".svg") (badgeSource mc (1,2,3))
  forM_ [ ("Fine", [fineTTF, fineBoldTTF, fineItalicTTF, fineBoldItalicTTF])
        , ("Mono", [monoTTF, monoBoldTTF, monoItalicTTF, monoBoldItalicTTF]) ] $
    \(family, fonts) -> forM_ (zip ["Regular","Bold","Italic","BoldItalic"] fonts) $
      \(style, bytes) -> BS.writeFile (dir </> "CMeDit" ++ family ++ "-" ++ style ++ ".ttf") bytes

-- Reference pixels and classifier answers are test outputs only.
reference :: FilePath -> IO ()
reference dir = do
  let save file (Just img) = BS.writeFile (dir </> file) (BS.pack (elems (imgPix img)))
      save file Nothing = fail ("failed to rasterise " ++ file)
  forM_ [(18,20), (64,64), (99,100), (128,96), (96,128), (192,192)] $ \(w,h) ->
    forM_ kinds $ \k -> save (name k ++ "-" ++ show w ++ "x" ++ show h ++ ".rgba") (iconImage k w h)
  -- badgeImage passes a 64-unit crop in the virtual coordinate system,
  -- now much larger than 64. Render the complete original badge SVG.
  forM_ badges $ \(key, mc) -> do
    let svg = badgeSource mc (18,93,170)
        (w,h) = vecDims (64,64)
    sc <- either (fail . show) pure (parseSvg defaultSvgEnv { seResolve = const Nothing } svg)
    forM_ [12, 28, 57] $ \d ->
      save (key ++ "-" ++ show d ++ ".rgba") (fst <$> rasterVec sc (0,0,w,h) d d)
  let words' = buildNames ++ licenseNames ++ shellRc ++ textNames ++
               ["thing." ++ ext | (ext,_) <- extTable] ++
               [".md", "x.log.1", "x.log.10", "x.log.1.gz", "foo.1", "README.md", ".env",
                "COPYING.txt", "COPYING.doc", "Makefile.inc", "Containerfile.dev", "CMakeLists.txt",
                "setup.py", "src.RS", ".weird", ".weird.unknown", "file.", "???", "noext"]
  writeFile (dir </> "names.tsv") $ unlines [n ++ "\t" ++ name (iconKindFor n False) | n <- words']

main :: IO ()
main = getArgs >>= \case
  ["export", dir] -> export dir
  ["reference", dir] -> reference dir
  _ -> fail "usage: artwork (export|reference) DIR"
