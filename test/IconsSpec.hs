-- | Tests for "Cmedit.Icons", the bundled icon set of the graphical folder
-- view (plan 0047): every icon parses and rasterises to exactly the size
-- asked for, the classifier, and the one-cell fallback glyphs.
--
-- Spec.hs calls 'iconsSpec' with its own @check@.
module IconsSpec (iconsSpec) where

import qualified Data.ByteString as BS
import Data.Array.Unboxed ((!))
import Data.Maybe (isJust)

import Cmedit.Icons
import Cmedit.Image (Image(..))
import Cmedit.Width (charWidth)

iconsSpec :: (String -> Bool -> IO ()) -> IO ()
iconsSpec check = do
  sourceTests check
  rasterTests check
  classifyTests check
  glyphTests check

allKinds :: [IconKind]
allKinds = [minBound .. maxBound]

sourceTests :: (String -> Bool -> IO ()) -> IO ()
sourceTests check = do
  check "icons: every kind has SVG source" (all (not . BS.null . iconSvg) allKinds)
  check "icons: no SVG uses <text>" (not (any (BS.isInfixOf "<text" . iconSvg) allKinds))
  mapM_ (\k -> check ("icons: " ++ show k ++ " parses") (isJust (iconScene k))) allKinds
  check "icons: every kind has a label" (all (not . null . iconLabel) allKinds)
  check "icons: parent tile" (iconParentKind == IkFolderUp)

-- Opaque (alpha >= 128) pixels of an image.
opaque :: Image -> Int
opaque img = length [ () | i <- [0 .. imgW img * imgH img - 1], imgPix img ! (4 * i + 3) >= 128 ]

-- Opaque pixels in the given columns (to check centring).
opaqueCols :: Image -> [Int] -> Int
opaqueCols img xs = length [ () | y <- [0 .. imgH img - 1], x <- xs
                                , imgPix img ! (4 * (y * imgW img + x) + 3) >= 128 ]

rasterTests :: (String -> Bool -> IO ()) -> IO ()
rasterTests check = do
  mapM_ (\k -> do
           let sized w h = case iconImage k w h of
                 Just img -> imgW img == w && imgH img == h
                             && let o = opaque img; n = w * h
                                in o * 100 >= n * 15 && o * 100 <= n * 90
                 Nothing -> False
           check ("icons: " ++ show k ++ " at 48x48") (sized 48 48)
           check ("icons: " ++ show k ++ " at 96x64") (sized 96 64)
           check ("icons: " ++ show k ++ " at 32x32") (sized 32 32))
        allKinds
  -- A wide box: the picture is centred, the side margins are empty.
  case iconImage IkFolder 96 64 of
    Just img -> do
      check "icons: wide box leaves the sides clear" (opaqueCols img ([0 .. 12] ++ [83 .. 95]) == 0)
      check "icons: wide box draws in the middle" (opaqueCols img [40 .. 55] > 0)
    Nothing -> check "icons: wide folder" False
  case iconImage IkPdf 40 100 of
    Just img -> check "icons: tall box leaves the top clear"
                  (imgW img == 40 && imgH img == 100 && opaqueCols (topRows img 25) [0 .. 39] == 0)
    Nothing -> check "icons: tall pdf" False
  check "icons: zero size refused" (not (isJust (iconImage IkFile 0 10)))
  check "icons: negative size refused" (not (isJust (iconImage IkFile 10 (-1))))
  check "icons: huge size refused" (not (isJust (iconImage IkFile 100000 100000)))
  where
    topRows img n = img { imgH = n }

classifyTests :: (String -> Bool -> IO ()) -> IO ()
classifyTests check = do
  let is name path dir k =
        let got = iconKindFor path dir
        in check ("icons: classify " ++ name ++ " (got " ++ show got ++ ")") (got == k)
  is "dir" "src" True IkFolder
  is "dir with ext" "foo.pdf" True IkFolder
  is "dir dotted" ".git" True IkFolder
  is "parent" ".." True IkFolderUp
  is "parent path" "/a/b/.." True IkFolderUp
  is "haskell" "src/Cmedit/Icons.hs" False IkHaskell
  is "cabal" "cmedit.cabal" False IkHaskell
  is "upper ext" "REPORT.PDF" False IkPdf
  is "mixed ext" "Photo.JpEg" False IkImage
  is "png" "a.png" False IkImage
  is "jxl" "a.jxl" False IkImage
  is "svg" "logo.svg" False IkVector
  is "svgz" "logo.svgz" False IkVector
  is "csv" "data.csv" False IkCsv
  is "tsv" "data.tsv" False IkCsv
  is "xlsx" "book.xlsx" False IkSpreadsheet
  is "ods" "book.ods" False IkSpreadsheet
  is "docx" "letter.docx" False IkDocument
  is "odt" "letter.odt" False IkDocument
  is "rtf" "letter.rtf" False IkDocument
  is "epub" "novel.epub" False IkBook
  is "pptx" "deck.pptx" False IkPresentation
  is "zip" "a.zip" False IkArchive
  is "tar.gz" "a.tar.gz" False IkArchive
  is "jar" "a.jar" False IkArchive
  is "markdown" "README.md" False IkMarkdown
  is "readme" "README" False IkText
  is "txt" "notes.txt" False IkText
  is "python" "x.py" False IkPython
  is "js" "x.mjs" False IkJavaScript
  is "ts" "x.tsx" False IkTypeScript
  is "c" "x.c" False IkC
  is "cpp header" "x.hpp" False IkC
  is "rust" "main.rs" False IkRust
  is "go" "main.go" False IkGo
  is "shell" "build.sh" False IkShell
  is "bashrc" ".bashrc" False IkShell
  is "html" "index.html" False IkHtml
  is "xml" "pom.xml" False IkXml
  is "css" "site.scss" False IkCss
  is "sql" "q.sql" False IkSql
  is "json" "package.json" False IkJson
  is "yaml" "ci.yml" False IkConfig
  is "toml" "Cargo.toml" False IkConfig
  is "gitignore" ".gitignore" False IkConfig
  is "env dotfile" ".env" False IkConfig
  is "editorconfig" ".editorconfig" False IkConfig
  is "lock" "Cargo.lock" False IkConfig
  is "java" "Main.java" False IkCode
  is "makefile" "Makefile" False IkBuild
  is "makefile lower" "makefile" False IkBuild
  is "gnumakefile" "GNUmakefile" False IkBuild
  is "makefile.am" "Makefile.am" False IkBuild
  is "dockerfile" "Dockerfile" False IkBuild
  is "dockerfile.dev" "Dockerfile.dev" False IkBuild
  is "cmakelists" "CMakeLists.txt" False IkBuild
  is "license" "LICENSE" False IkLicense
  is "licence.md" "LICENCE.md" False IkLicense
  is "copying" "COPYING" False IkLicense
  is "log" "app.log" False IkLog
  is "rotated log" "app.log.1" False IkLog
  is "font" "x.woff2" False IkFont
  is "audio" "x.flac" False IkAudio
  is "video" "x.mkv" False IkVideo
  is "exe" "x.exe" False IkBinary
  is "so" "libfoo.so" False IkBinary
  is "no ext" "somefile" False IkFile
  is "unknown ext" "x.qqq" False IkFile
  is "trailing dot" "x." False IkFile
  is "trailing slash dir" "src/" True IkFolder

glyphTests :: (String -> Bool -> IO ()) -> IO ()
glyphTests check = do
  check "icons: cell glyphs are one cell"
    (all (\k -> charWidth (fst (iconCellGlyph k)) == 1) allKinds)
  check "icons: folder glyph differs from files"
    (fst (iconCellGlyph IkFolder) /= fst (iconCellGlyph IkText))
