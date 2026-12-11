{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE LambdaCase, TupleSections #-}
-- | The bundled icon set of the graphical folder view (plan 0047): one SVG
-- per family of file the editor understands, a folder and a parent-folder
-- tile, and the classifier that picks one for a path.
--
-- A leaf: pure, no IO, nothing from the editor. The icons are our own SVG
-- source, written here with a few combinators so the set stays consistent
-- (one 64 × 64 viewBox; a white sheet with a folded corner outlined in the
-- family colour, a pictogram in its upper half and a coloured badge carrying
-- the family's lettering). Lettering is drawn with a small stroke font
-- ('strokeText'), never SVG @\<text\>@: fonts are an IO dependency and the
-- icons must render the same everywhere.
--
-- Each icon is parsed to a 'Scene' at most once ('iconScene', a lazy array
-- of CAFs), and 'iconImage' rasterises it at exactly the requested size
-- through "Cmedit.VecView" (the same path the SVG view uses), keeping the
-- aspect ratio and centring it on a transparent background.
--
-- The colours are chosen to read on dark and light backgrounds alike, and
-- under a translucent selection tint: solid fills, a 2-unit outline.
module Cmedit.Icons
  ( IconKind(..)
  , iconKindFor
  , iconParentKind
  , iconSvg
  , iconScene
  , iconImage
  , badgeImage
  , iconCellGlyph
  , iconLabel
  , iconColor
  ) where

import Data.Array (Array, listArray, (!))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import Data.Char (toLower, isDigit)
import Data.List (isPrefixOf)
import Data.Word (Word8)
import Numeric (showHex)
import System.FilePath (takeExtension, takeFileName, dropTrailingPathSeparator)

import Cmedit.Geom (rectW, rectH)
import Cmedit.Image (Image)
import Cmedit.Scene (Scene(..))
import Cmedit.Svg (SvgEnv(..), defaultSvgEnv, parseSvg)
import Cmedit.VecView (rasterVec, vecDims, maxVecRasterPixels)

------------------------------------------------------------------------------
-- Kinds

-- | One icon of the set. Families the editor opens in a view of their own
-- (CSV table, workbook, PDF, reflowed documents, image and SVG view,
-- archive listing) have their own kind; source code has a few
-- per-language kinds with their customary colours and a generic one.
data IconKind
  = IkFolder
  | IkFolderUp        -- ^ The @..@ tile.
  | IkFile            -- ^ Nothing more specific is known.
  | IkText
  | IkMarkdown
  | IkCode            -- ^ Source in a language without its own icon.
  | IkHaskell
  | IkPython
  | IkJavaScript
  | IkTypeScript
  | IkC               -- ^ C, C++, Objective-C.
  | IkRust
  | IkGo
  | IkShell
  | IkHtml
  | IkXml
  | IkCss
  | IkSql
  | IkJson
  | IkConfig          -- ^ YAML, TOML, INI, dotfiles, lock files.
  | IkBuild           -- ^ Makefile, Dockerfile, CMake, Gradle, ...
  | IkLicense
  | IkLog
  | IkCsv
  | IkSpreadsheet
  | IkDocument        -- ^ DOCX, ODT, RTF.
  | IkPresentation
  | IkPdf
  | IkBook            -- ^ EPUB and other e-books.
  | IkImage
  | IkVector          -- ^ SVG and other vector pictures.
  | IkArchive
  | IkBinary          -- ^ Executables, libraries, objects, databases, disk images.
  | IkFont
  | IkAudio
  | IkVideo
  deriving (Eq, Ord, Show, Enum, Bounded)

-- | The kind of the @..@ tile.
iconParentKind :: IconKind
iconParentKind = IkFolderUp

-- | The icon for a directory entry. Names are matched case-insensitively:
-- well-known file names first (Makefile, Dockerfile, LICENSE, README,
-- dotfiles), then the extension.
iconKindFor :: FilePath -> Bool -> IconKind
iconKindFor path isDir
  | isDir = if name == ".." then IkFolderUp else IkFolder
  | Just k <- byName = k
  | isLogRotation = IkLog
  | Just k <- lookup ext extTable = k
  | "." `isPrefixOf` name, length name > 1, '.' `notElem` drop 1 name = IkConfig
  | otherwise = IkFile
  where
    name = map toLower (takeFileName (dropTrailingPathSeparator path))
    ext = drop 1 (map toLower (takeExtension name))
    base = takeWhile (/= '.') name
    byName
      | name `elem` buildNames = Just IkBuild
      | any (`isPrefixOf` name) ["makefile", "gnumakefile", "dockerfile", "containerfile"] = Just IkBuild
      | name == "cmakelists.txt" = Just IkBuild
      | base `elem` licenseNames && ext `elem` ["", "txt", "md"] = Just IkLicense
      | name `elem` shellRc = Just IkShell
      | name `elem` textNames = Just IkText
      | otherwise = Nothing
    -- app.log.1 (syslog.2.gz is an archive: it does not end in a number).
    isLogRotation = case reverse (splitDots name) of
      (n : "log" : _ : _) -> all isDigit n && not (null n)
      _ -> False
    splitDots s = case break (== '.') s of
      (a, []) -> [a]
      (a, _ : r) -> a : splitDots r

buildNames, licenseNames, shellRc, textNames :: [String]
buildNames =
  [ "rakefile", "justfile", "jenkinsfile", "vagrantfile", "procfile", "build"
  , "workspace", "build.bazel", "workspace.bazel", "meson.build", "sconstruct"
  , "gemfile", "brewfile", "podfile", "setup.py", "build.gradle", "settings.gradle" ]
licenseNames = ["license", "licence", "copying", "notice", "unlicense", "copyright"]
shellRc =
  [ ".bashrc", ".bash_profile", ".bash_logout", ".bash_aliases", ".zshrc", ".zprofile"
  , ".zshenv", ".profile", ".kshrc", ".inputrc" ]
textNames = ["readme", "changelog", "changes", "authors", "contributors", "todo", "news", "install", "history"]

extTable :: [(String, IconKind)]
extTable = concatMap (\(k, es) -> map (, k) es)
  [ (IkText, ["txt", "text", "nfo", "rst", "adoc", "asciidoc", "org", "tex", "bib", "diff", "patch", "1", "man"])
  , (IkMarkdown, ["md", "markdown", "mdown", "mkd", "mkdn", "mdx"])
  , (IkHaskell, ["hs", "lhs", "hsc", "hs-boot", "cabal"])
  , (IkPython, ["py", "pyw", "pyi", "pyx", "ipynb"])
  , (IkJavaScript, ["js", "mjs", "cjs", "jsx"])
  , (IkTypeScript, ["ts", "tsx", "mts", "cts"])
  , (IkC, ["c", "h", "cpp", "cc", "cxx", "c++", "hpp", "hh", "hxx", "h++", "m", "mm", "ino", "cu"])
  , (IkRust, ["rs"])
  , (IkGo, ["go"])
  , (IkShell, ["sh", "bash", "zsh", "fish", "ksh", "csh", "ps1", "psm1", "bat", "cmd"])
  , (IkCode, [ "java", "kt", "kts", "scala", "sc", "swift", "rb", "php", "pl", "pm", "lua", "r"
             , "jl", "dart", "ex", "exs", "erl", "hrl", "clj", "cljs", "cljc", "elm", "ml", "mli"
             , "fs", "fsx", "fsi", "cs", "vb", "zig", "nim", "d", "asm", "s", "f", "f90", "f95"
             , "groovy", "tcl", "vim", "el", "lisp", "lsp", "scm", "ss", "rkt", "hx", "ftl"
             , "jinja", "jinja2", "j2", "proto", "graphql", "gql", "sol", "v", "sv", "vhd", "vhdl"
             , "awk", "sed", "purs", "idr", "agda", "lean", "coffee", "pas", "ada", "adb", "cob" ])
  , (IkHtml, ["html", "htm", "xhtml", "shtml", "vue", "svelte", "astro", "erb", "hbs", "mustache"])
  , (IkXml, ["xml", "xsl", "xslt", "xsd", "dtd", "plist", "rss", "atom", "xaml", "csproj", "fsproj", "vcxproj", "resx", "wsdl"])
  , (IkCss, ["css", "scss", "sass", "less", "styl"])
  , (IkSql, ["sql", "psql", "pgsql", "ddl"])
  , (IkJson, ["json", "jsonc", "json5", "geojson", "ndjson", "jsonl", "webmanifest", "har"])
  , (IkConfig, [ "yaml", "yml", "toml", "ini", "conf", "cfg", "config", "properties", "env", "lock"
               , "editorconfig", "gitignore", "gitattributes", "gitmodules", "service", "desktop", "reg", "rc" ])
  , (IkBuild, ["mk", "mak", "cmake", "gradle", "bazel", "bzl", "ninja", "nix", "dockerfile", "sbt", "pom"])
  , (IkLog, ["log", "out", "err"])
  , (IkCsv, ["csv", "tsv", "psv", "tab"])
  , (IkSpreadsheet, ["xlsx", "xlsm", "xltx", "xls", "ods", "numbers"])
  , (IkDocument, ["docx", "docm", "dotx", "doc", "odt", "ott", "rtf", "pages", "wpd"])
  , (IkPresentation, ["pptx", "pptm", "ppt", "odp", "key"])
  , (IkPdf, ["pdf"])
  , (IkBook, ["epub", "mobi", "azw", "azw3", "fb2", "cbz", "cbr", "djvu"])
  , (IkImage, [ "png", "jpg", "jpeg", "jpe", "jfif", "gif", "bmp", "webp", "jxl", "ppm", "pgm"
              , "pbm", "pnm", "ico", "cur", "tif", "tiff", "heic", "heif", "avif", "tga", "psd", "qoi", "xcf", "raw", "dng" ])
  , (IkVector, ["svg", "svgz", "eps", "ai", "odg", "emf", "wmf"])
  , (IkArchive, [ "zip", "jar", "war", "ear", "apk", "aar", "ipa", "xpi", "crx", "vsix", "whl", "egg"
                , "nupkg", "kmz", "usdz", "gz", "tgz", "xz", "txz", "bz2", "tbz2", "zst", "7z", "rar"
                , "tar", "lz", "lzma", "lz4", "z", "cpio", "deb", "rpm", "cab", "snap", "appimage", "pkg" ])
  , (IkBinary, [ "exe", "dll", "so", "dylib", "o", "a", "obj", "lib", "bin", "class", "pyc", "pyo"
               , "wasm", "dat", "db", "sqlite", "sqlite3", "iso", "img", "dmg", "elf", "hi", "dyn_hi"
               , "dyn_o", "beam", "msi", "sys", "ko" ])
  , (IkFont, ["ttf", "otf", "woff", "woff2", "eot", "ttc", "pfb", "pfa", "fon"])
  , (IkAudio, ["mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "wav", "aif", "aiff", "mid", "midi", "wma", "ape"])
  , (IkVideo, ["mp4", "mkv", "mov", "webm", "avi", "wmv", "m4v", "mpg", "mpeg", "flv", "ogv", "3gp", "ts_video"])
  ]

-- | A short human name for the kind.
iconLabel :: IconKind -> String
iconLabel = \case
  IkFolder -> "Folder"
  IkFolderUp -> "Parent folder"
  IkFile -> "File"
  IkText -> "Text file"
  IkMarkdown -> "Markdown document"
  IkCode -> "Source code"
  IkHaskell -> "Haskell source"
  IkPython -> "Python source"
  IkJavaScript -> "JavaScript source"
  IkTypeScript -> "TypeScript source"
  IkC -> "C/C++ source"
  IkRust -> "Rust source"
  IkGo -> "Go source"
  IkShell -> "Shell script"
  IkHtml -> "HTML document"
  IkXml -> "XML document"
  IkCss -> "Style sheet"
  IkSql -> "SQL script"
  IkJson -> "JSON data"
  IkConfig -> "Configuration"
  IkBuild -> "Build file"
  IkLicense -> "Licence"
  IkLog -> "Log file"
  IkCsv -> "CSV table"
  IkSpreadsheet -> "Spreadsheet"
  IkDocument -> "Word document"
  IkPresentation -> "Presentation"
  IkPdf -> "PDF document"
  IkBook -> "E-book"
  IkImage -> "Image"
  IkVector -> "Vector image"
  IkArchive -> "Archive"
  IkBinary -> "Binary file"
  IkFont -> "Font"
  IkAudio -> "Audio"
  IkVideo -> "Video"

------------------------------------------------------------------------------
-- Colours

type RGB = (Word8, Word8, Word8)

-- | The family colour of a kind: the badge, the outline's hue, and the
-- colour of the one-cell fallback glyph.
iconColor :: IconKind -> RGB
iconColor = \case
  IkFolder -> (0xF2, 0xB1, 0x34)
  IkFolderUp -> (0xF2, 0xB1, 0x34)
  IkFile -> (0x8A, 0x96, 0xA3)
  IkText -> (0x6B, 0x7A, 0x8A)
  IkMarkdown -> (0x4A, 0x5E, 0x78)
  IkCode -> (0x5C, 0x6B, 0xC0)
  IkHaskell -> (0x6E, 0x4F, 0xA8)
  IkPython -> (0x34, 0x72, 0xB0)
  IkJavaScript -> (0xE8, 0xB9, 0x10)
  IkTypeScript -> (0x31, 0x78, 0xC6)
  IkC -> (0x1B, 0x5F, 0x9E)
  IkRust -> (0xC8, 0x4B, 0x24)
  IkGo -> (0x00, 0xA3, 0xCC)
  IkShell -> (0x3A, 0x47, 0x52)
  IkHtml -> (0xE3, 0x55, 0x2B)
  IkXml -> (0xB0, 0x6A, 0x1E)
  IkCss -> (0x7B, 0x4C, 0xC4)
  IkSql -> (0xD9, 0x80, 0x0B)
  IkJson -> (0xA8, 0x8A, 0x10)
  IkConfig -> (0x60, 0x70, 0x80)
  IkBuild -> (0x4E, 0x7A, 0x5C)
  IkLicense -> (0xB8, 0x8A, 0x1C)
  IkLog -> (0x5F, 0x7D, 0x8B)
  IkCsv -> (0x22, 0xA0, 0x5A)
  IkSpreadsheet -> (0x12, 0x7C, 0x44)
  IkDocument -> (0x2B, 0x5B, 0xA8)
  IkPresentation -> (0xD0, 0x47, 0x23)
  IkPdf -> (0xD9, 0x30, 0x25)
  IkBook -> (0x8A, 0x4F, 0xC0)
  IkImage -> (0xD0, 0x3B, 0x7A)
  IkVector -> (0xF0, 0x8C, 0x00)
  IkArchive -> (0x8D, 0x6E, 0x55)
  IkBinary -> (0x45, 0x50, 0x5C)
  IkFont -> (0x9C, 0x3D, 0x54)
  IkAudio -> (0x00, 0x8F, 0x86)
  IkVideo -> (0xD8, 0x2C, 0x55)

-- | Text colour on the badge: dark on the light badges, white elsewhere.
badgeInk :: IconKind -> String
badgeInk k = if luma (iconColor k) > 150 then "#2B2B2B" else "#FFFFFF"

luma :: RGB -> Double
luma (r, g, b) = 0.299 * fromIntegral r + 0.587 * fromIntegral g + 0.114 * fromIntegral b

hex :: RGB -> String
hex (r, g, b) = '#' : concatMap h2 [r, g, b]
  where h2 v = let s = showHex v "" in if length s < 2 then '0' : s else s

-- | Mix towards black (t < 0) or white (t > 0).
shade :: Double -> RGB -> RGB
shade t (r, g, b) = (f r, f g, f b)
  where f v = let x = fromIntegral v :: Double
                  y = if t < 0 then x * (1 + t) else x + (255 - x) * t
              in fromIntegral (max 0 (min 255 (round y :: Int)))

-- | The one-cell glyph and colour standing in for the icon on a terminal
-- without pixel graphics. Every glyph is one cell wide.
iconCellGlyph :: IconKind -> (Char, RGB)
iconCellGlyph k = (glyph, iconColor k)
  where glyph = case k of
          IkFolder -> '\x25B0'     -- ▰
          IkFolderUp -> '\x25B2'   -- ▲
          IkFile -> '\x25A1'       -- □
          _ -> '\x25A0'            -- ■

------------------------------------------------------------------------------
-- SVG building blocks

num :: Double -> String
num v
  | abs (v - fromIntegral r) < 1e-6 = show r
  | otherwise = let n = round (v * 100) :: Int
                    sgn = if n < 0 then "-" else ""
                    a = abs n
                    (q, m) = a `divMod` 100
                    frac = if m `mod` 10 == 0 then show (m `div` 10) else (if m < 10 then "0" else "") ++ show m
                in sgn ++ show q ++ "." ++ frac
  where r = round v :: Int

type Pt = (Double, Double)

polyD :: [Pt] -> String
polyD [] = ""
polyD ((x, y) : r) = "M" ++ num x ++ " " ++ num y ++ concatMap (\(a, b) -> "L" ++ num a ++ " " ++ num b) r

attrs :: [(String, String)] -> String
attrs = concatMap (\(k, v) -> ' ' : k ++ "=\"" ++ v ++ "\"")

path :: [(String, String)] -> String -> String
path as d = "<path" ++ attrs (("d", d) : as) ++ "/>"

strokeP :: String -> Double -> String -> String
strokeP col w = path [("fill", "none"), ("stroke", col), ("stroke-width", num w)
                     , ("stroke-linecap", "round"), ("stroke-linejoin", "round")]

fillP :: String -> String -> String
fillP col = path [("fill", col)]

rect :: Double -> Double -> Double -> Double -> Double -> [(String, String)] -> String
rect x y w h rx as = "<rect" ++ attrs ([("x", num x), ("y", num y), ("width", num w), ("height", num h)]
                                       ++ [("rx", num rx) | rx > 0] ++ as) ++ "/>"

circle :: Double -> Double -> Double -> [(String, String)] -> String
circle cx cy r as = "<circle" ++ attrs ([("cx", num cx), ("cy", num cy), ("r", num r)] ++ as) ++ "/>"

svgDoc :: String -> String -> String
svgDoc defs body =
  "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\" width=\"64\" height=\"64\">"
  ++ (if null defs then "" else "<defs>" ++ defs ++ "</defs>") ++ body ++ "</svg>"

gradient :: String -> String -> String -> String
gradient gid top bottom =
  "<linearGradient id=\"" ++ gid ++ "\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\">"
  ++ "<stop offset=\"0\" stop-color=\"" ++ top ++ "\"/>"
  ++ "<stop offset=\"1\" stop-color=\"" ++ bottom ++ "\"/></linearGradient>"

------------------------------------------------------------------------------
-- Stroke font
--
-- Glyphs on a 4 × 6 grid (y down), as polylines, drawn with round caps.

glyphStrokes :: Char -> [[Pt]]
glyphStrokes = \case
  'A' -> [[(0,6),(0,2),(2,0),(4,2),(4,6)], [(0,4),(4,4)]]
  'B' -> [[(0,3),(0,0),(3,0),(4,1),(4,2),(3,3),(0,3),(0,6),(3,6),(4,5),(4,4),(3,3)]]
  'C' -> [[(4,1),(3,0),(1,0),(0,1),(0,5),(1,6),(3,6),(4,5)]]
  'D' -> [[(0,0),(0,6),(2.5,6),(4,4.5),(4,1.5),(2.5,0),(0,0)]]
  'E' -> [[(4,0),(0,0),(0,6),(4,6)], [(0,3),(3,3)]]
  'F' -> [[(4,0),(0,0),(0,6)], [(0,3),(3,3)]]
  'G' -> [[(4,1),(3,0),(1,0),(0,1),(0,5),(1,6),(3,6),(4,5),(4,3.2),(2.4,3.2)]]
  'H' -> [[(0,0),(0,6)], [(4,0),(4,6)], [(0,3),(4,3)]]
  'I' -> [[(1,0),(3,0)], [(2,0),(2,6)], [(1,6),(3,6)]]
  'J' -> [[(4,0),(4,5),(3,6),(1,6),(0,5)]]
  'K' -> [[(0,0),(0,6)], [(4,0),(0,3.6)], [(1.4,2.4),(4,6)]]
  'L' -> [[(0,0),(0,6),(4,6)]]
  'M' -> [[(0,6),(0,0),(2,3),(4,0),(4,6)]]
  'N' -> [[(0,6),(0,0),(4,6),(4,0)]]
  'O' -> [oRing]
  'P' -> [[(0,6),(0,0),(3,0),(4,1),(4,2),(3,3),(0,3)]]
  'Q' -> [oRing, [(2.6,4.6),(4,6)]]
  'R' -> [[(0,6),(0,0),(3,0),(4,1),(4,2),(3,3),(0,3)], [(2,3),(4,6)]]
  'S' -> [[(4,1),(3,0),(1,0),(0,1),(0,2),(1,3),(3,3),(4,4),(4,5),(3,6),(1,6),(0,5)]]
  'T' -> [[(0,0),(4,0)], [(2,0),(2,6)]]
  'U' -> [[(0,0),(0,5),(1,6),(3,6),(4,5),(4,0)]]
  'V' -> [[(0,0),(2,6),(4,0)]]
  'W' -> [[(0,0),(1,6),(2,2.5),(3,6),(4,0)]]
  'X' -> [[(0,0),(4,6)], [(4,0),(0,6)]]
  'Y' -> [[(0,0),(2,3),(4,0)], [(2,3),(2,6)]]
  'Z' -> [[(0,0),(4,0),(0,6),(4,6)]]
  '0' -> [oRing]
  '1' -> [[(1,1),(2,0),(2,6)], [(1,6),(3,6)]]
  '<' -> [[(3.6,0.6),(0.4,3),(3.6,5.4)]]
  '>' -> [[(0.4,0.6),(3.6,3),(0.4,5.4)]]
  '/' -> [[(3.2,-0.4),(0.8,6.4)]]
  '_' -> [[(0,6),(4,6)]]
  '{' -> [[(3.2,0),(2.2,0.5),(2.2,2.4),(1,3),(2.2,3.6),(2.2,5.5),(3.2,6)]]
  '}' -> [[(0.8,0),(1.8,0.5),(1.8,2.4),(3,3),(1.8,3.6),(1.8,5.5),(0.8,6)]]
  '+' -> [[(2,1.4),(2,4.6)], [(0.4,3),(3.6,3)]]
  _ -> []
  where oRing = [(1,0),(3,0),(4,1),(4,5),(3,6),(1,6),(0,5),(0,1),(1,0)]

-- | Path data for a string, centred on @(cx, cy)@, at @s@ units per grid step.
strokeText :: Double -> Double -> Double -> String -> String
strokeText s cx cy str =
  let adv = 4 * s + gap
      gap = 1.8 * s
      n = length str
      total = fromIntegral n * 4 * s + fromIntegral (max 0 (n - 1)) * gap
      x0 = cx - total / 2
      y0 = cy - 3 * s
  in concat [ polyD [ (x0 + fromIntegral i * adv + gx * s, y0 + gy * s) | (gx, gy) <- stroke ]
            | (i, c) <- zip [0 :: Int ..] str, stroke <- glyphStrokes c ]

------------------------------------------------------------------------------
-- The icons

-- | The document sheet: x 16 .. 53, y 4 .. 60, folded corner at top right.
sheetOutline :: String
sheetOutline = "M19 4H41L53 16V57A3 3 0 0 1 50 60H19A3 3 0 0 1 16 57V7A3 3 0 0 1 19 4Z"

docIcon :: IconKind -> String -> String -> String
docIcon k picto label =
  let c = iconColor k
      edge = hex (shade (-0.25) c)
      defs = gradient "pg" "#FFFFFF" "#E9EDF1"
             ++ "<clipPath id=\"sheet\"><path d=\"" ++ sheetOutline ++ "\"/></clipPath>"
      -- the page, then its pictogram kept on the page, then the outline and
      -- the folded corner over both: the corner folds over the picture
      sheet = path [("fill", "url(#pg)")] sheetOutline
      outline = path [("fill", "none"), ("stroke", edge), ("stroke-width", "2"), ("stroke-linejoin", "round")] sheetOutline
      onSheet = "<g clip-path=\"url(#sheet)\">" ++ picto ++ "</g>"
      fold = path [("fill", hex (shade 0.55 c)), ("stroke", edge), ("stroke-width", "2"), ("stroke-linejoin", "round")]
                  "M41 4V13A3 3 0 0 0 44 16H53Z"
      badge
        | null label = ""
        | otherwise =
            fillP (hex (shade (-0.45) c)) "M10 50L16 50L16 56Z"
            ++ rect 10 35 37 16 2.5 [("fill", hex c)]
            ++ strokeP (badgeInk k) (if length label >= 4 then 1.7 else 2) (strokeText (if length label >= 4 then 1.15 else 1.3) 28.5 43 label)
  in svgDoc defs (sheet ++ onSheet ++ outline ++ fold ++ badge)

grey, greyD :: String
grey = "#B4BEC9"
greyD = "#8995A2"

-- Text lines in the pictogram area (x 21 .. 47, y 9 .. 31).
textLines :: String
textLines = strokeP grey 2.4 "M22 11H36M22 17H47M22 23H44M22 29H47"

pictogram :: IconKind -> String
pictogram k = case k of
  IkFile -> strokeP grey 2.4 "M22 11H36M22 17H47M22 23H44M22 29H47M22 35H40M22 41H47M22 47H43"
  IkText -> textLines
  IkMarkdown -> strokeP col 3 "M22 11H33" ++ strokeP grey 2.4 "M22 18H47M22 23H44M22 29H47"
  IkLog -> concat [ circle 23 (y - 0.0) 1.8 [("fill", cc)] | (y, cc) <- [(11, "#3BAA5C"), (17, "#3BAA5C"), (23, "#E0A100"), (29, "#D9372B")] ]
           ++ strokeP grey 2.4 "M28 11H37M28 17H47M28 23H43M28 29H46"
  IkLicense -> strokeP grey 2.4 "M22 11H36M22 17H40M22 23H34"
               ++ fillP (sh (-0.2)) "M38 27L36 34L39.5 32.5L41 35.5L42.5 28ZM45 27L47 34L43.5 32.5L42 35.5L40.5 28Z"
               ++ circle 41.5 24 6 [("fill", col)] ++ circle 41.5 24 3.4 [("fill", "none"), ("stroke", "#FFFFFF"), ("stroke-width", "1.4")]
  IkConfig -> gear 34 21 10 7 3.4
  IkBuild -> cube
  IkCsv -> grid False
  IkSpreadsheet -> grid True
  IkDocument -> strokeP col 2.4 "M22 11H36" ++ strokeP grey 2.4 "M22 17H47M22 23H47M22 29H40"
  IkPdf -> strokeP grey 2.4 "M22 11H36M22 17H47M22 23H44"
           ++ path [("fill", "none"), ("stroke", col), ("stroke-width", "2"), ("stroke-linejoin", "round")]
                   "M24 31C28 27 31 18 30 14C29 11 26 13 28 17C30 21 36 27 44 28C47 28 46 25 42 26C36 27 28 31 24 31Z"
  IkPresentation -> rect 21 9 26 18 1.5 [("fill", sh 0.8), ("stroke", col), ("stroke-width", "1.6")]
                    ++ rect 25 18 4 6 0 [("fill", col)] ++ rect 31 14 4 10 0 [("fill", col)] ++ rect 37 16 4 8 0 [("fill", sh (-0.25))]
                    ++ strokeP greyD 1.8 "M34 27V31M30 31H38"
  IkBook -> fillP col "M22 3V17L25 14L28 17V3Z" ++ strokeP grey 2.4 "M32 11H38M32 17H47M22 23H47M22 29H44"
  IkImage -> rect 20 9 27 23 2.5 [("fill", "#DCEFFF"), ("stroke", sh (-0.2)), ("stroke-width", "1.6")]
             ++ circle 39 16 3 [("fill", "#F5B400")]
             ++ fillP "#3D9B5A" "M21 31L29 20L35 27L38 24L46 31Z"
  IkVector -> strokeP greyD 1.4 "M22 29L28 12M46 21L39 31"
              ++ strokeP col 2.6 "M22 29C28 12 39 31 46 21"
              ++ concat [ rect (x - 2) (y - 2) 4 4 0.6 [("fill", "#FFFFFF"), ("stroke", sh (-0.25)), ("stroke-width", "1.4")]
                        | (x, y) <- [(22, 29), (46, 21)] ]
              ++ concat [ circle x y 1.8 [("fill", col)] | (x, y) <- [(28, 12), (39, 31)] ]
  IkArchive -> concat [ rect (if even i then 29 else 33) (5 + fromIntegral i * 3) 4 3 0 [("fill", sh (-0.15))] | i <- [0 .. 6 :: Int] ]
               ++ rect 28.5 26 9 7 1.5 [("fill", col), ("stroke", sh (-0.35)), ("stroke-width", "1.2")]
               ++ rect 31.5 28 3 3 0.6 [("fill", "#FFFFFF")]
  IkBinary -> strokeP greyD 1.5 (strokeText 0.95 31 12.5 "1010" ++ strokeText 0.95 31 24.5 "0110")
  IkFont -> strokeP col 3.2 (strokeText 2.4 34 20 "A")
  IkAudio -> fillP col "M28.5 13.5L44 10V27.5A3.8 3.3 0 1 1 41.5 24.4V16.2L31 18.4V30.5A3.8 3.3 0 1 1 28.5 27.4Z"
  IkVideo -> rect 20 9 27 22 3 [("fill", col)]
             ++ concat [ rect 21.5 y 2.4 2.4 0.4 [("fill", "#FFFFFF")] | y <- [11, 16.5, 22, 27.5] ]
             ++ concat [ rect 43 y 2.4 2.4 0.4 [("fill", "#FFFFFF")] | y <- [11, 16.5, 22, 27.5] ]
             ++ fillP "#FFFFFF" "M30 14L39 20L30 26Z"
  _ | isCode k -> codeLines col
    | otherwise -> textLines
  where col = hex (iconColor k)
        sh t = hex (shade t (iconColor k))

isCode :: IconKind -> Bool
isCode k = k `elem` [ IkCode, IkHaskell, IkPython, IkJavaScript, IkTypeScript, IkC, IkRust, IkGo
                    , IkShell, IkHtml, IkXml, IkCss, IkSql, IkJson ]

codeLines :: String -> String
codeLines col = strokeP col 2.4 "M22 11H30M26 23H33"
             ++ strokeP grey 2.4 "M33 11H37M26 17H45M36 23H44M22 29H38"

grid :: Bool -> String
grid book =
  let col = hex (iconColor (if book then IkSpreadsheet else IkCsv))
      dark = hex (shade (-0.2) (iconColor (if book then IkSpreadsheet else IkCsv)))
  in rect 21 9 26 23 1.5 [("fill", "#FFFFFF"), ("stroke", dark), ("stroke-width", "1.5")]
     ++ path [("fill", col)] "M22.5 9H45.5A1.5 1.5 0 0 1 47 10.5V15H21V10.5A1.5 1.5 0 0 1 22.5 9Z"
     ++ (if book then rect 21 15 7 17 0 [("fill", hex (shade 0.6 (iconColor IkSpreadsheet)))] else "")
     ++ strokeP dark 1.2 "M21 15H47M21 20.7H47M21 26.3H47M28 9V32M37.5 9V32"

-- A cog of @n@ teeth: outer radius @ro@, root radius @ri@, hole radius @rh@.
gear :: Double -> Double -> Double -> Double -> Double -> String
gear cx cy ro ri rh =
  let n = 8 :: Int
      step = 2 * pi / fromIntegral n
      pt r a = (cx + r * cos a, cy + r * sin a)
      tooth i = let a = fromIntegral i * step
                in [pt ri (a - 0.5 * step), pt ro (a - 0.2 * step), pt ro (a + 0.2 * step), pt ri (a + 0.5 * step)]
      outline = polyD (concatMap tooth [0 .. n - 1]) ++ "Z"
      col = iconColor IkConfig
      sh t = hex (shade t col)
  in path [("fill", hex col), ("stroke", sh (-0.25)), ("stroke-width", "1"), ("stroke-linejoin", "round")] outline
     ++ circle cx cy rh [("fill", "#FFFFFF")]

cube :: String
cube =
  let col = iconColor IkBuild
      sh t = hex (shade t col)
  in fillP (sh 0.35) "M34 8L44 13L34 18L24 13Z"
     ++ fillP (hex col) "M24 13L34 18V31L24 26Z"
     ++ fillP (sh (-0.3)) "M44 13L34 18V31L44 26Z"
     ++ strokeP (sh (-0.45)) 1.2 "M34 8L44 13V26L34 31L24 26V13ZM24 13L34 18L44 13M34 18V31"

badgeLabel :: IconKind -> String
badgeLabel = \case
  IkFile -> ""
  IkText -> "TXT"
  IkMarkdown -> "MD"
  IkCode -> "</>"
  IkHaskell -> "HS"
  IkPython -> "PY"
  IkJavaScript -> "JS"
  IkTypeScript -> "TS"
  IkC -> "C++"
  IkRust -> "RS"
  IkGo -> "GO"
  IkShell -> ">_"
  IkHtml -> "HTML"
  IkXml -> "XML"
  IkCss -> "CSS"
  IkSql -> "SQL"
  IkJson -> "{}"
  IkConfig -> "CFG"
  IkBuild -> "MAKE"
  IkLicense -> "LIC"
  IkLog -> "LOG"
  IkCsv -> "CSV"
  IkSpreadsheet -> "XLS"
  IkDocument -> "DOC"
  IkPresentation -> "PPT"
  IkPdf -> "PDF"
  IkBook -> "EPUB"
  IkImage -> "IMG"
  IkVector -> "SVG"
  IkArchive -> "ZIP"
  IkBinary -> "BIN"
  IkFont -> "FONT"
  IkAudio -> "AUD"
  IkVideo -> "VID"
  IkFolder -> ""
  IkFolderUp -> ""

folderIcon :: Bool -> String
folderIcon up =
  let c = iconColor IkFolder
      edge = hex (shade (-0.4) c)
      defs = gradient "fg" (hex (shade 0.25 c)) (hex c)
      back = path [("fill", hex (shade (-0.18) c)), ("stroke", edge), ("stroke-width", "2"), ("stroke-linejoin", "round")]
                  "M5 15A4 4 0 0 1 9 11H23.5A3 3 0 0 1 25.6 11.9L29.5 15.8H55A4 4 0 0 1 59 19.8V50A4 4 0 0 1 55 54H9A4 4 0 0 1 5 50Z"
      paper = rect 10 18 44 20 1.5 [("fill", "#FFFFFF"), ("stroke", hex (shade (-0.25) c)), ("stroke-width", "1")]
      front = path [("fill", "url(#fg)"), ("stroke", edge), ("stroke-width", "2"), ("stroke-linejoin", "round")]
                   "M5 26A3.5 3.5 0 0 1 8.5 22.5H55.5A3.5 3.5 0 0 1 59 26V50A4 4 0 0 1 55 54H9A4 4 0 0 1 5 50Z"
      shine = strokeP (hex (shade 0.5 c)) 1.4 "M8.5 25.5H55.5"
      arrow = path [("fill", "#FFFFFF"), ("stroke", edge), ("stroke-width", "1.6"), ("stroke-linejoin", "round")]
                   "M32 27.5L41.5 37H36V48H28V37H22.5Z"
  in svgDoc defs (back ++ paper ++ front ++ shine ++ (if up then arrow else ""))

iconSource :: IconKind -> String
iconSource = \case
  IkFolder -> folderIcon False
  IkFolderUp -> folderIcon True
  k -> docIcon k (pictogram k) (badgeLabel k)

------------------------------------------------------------------------------
-- Tables and rasterising

kinds :: [IconKind]
kinds = [minBound .. maxBound]

svgTable :: Array Int BS.ByteString
svgTable = listArray (0, length kinds - 1) [ BC.pack (iconSource k) | k <- kinds ]

sceneTable :: Array Int (Maybe Scene)
sceneTable = listArray (0, length kinds - 1) [ parseIcon (svgTable ! fromEnum k) | k <- kinds ]
  where parseIcon bs = either (const Nothing) Just (parseSvg defaultSvgEnv { seResolve = const Nothing } bs)

-- | The bundled SVG source of an icon.
iconSvg :: IconKind -> BS.ByteString
iconSvg k = svgTable ! fromEnum k

-- | The parsed icon (parsed once per session, on first use).
iconScene :: IconKind -> Maybe Scene
iconScene k = sceneTable ! fromEnum k

-- | A git status badge (plan 0050, section 5): a disc of @d × d@ pixels in
-- colour @col@ with a white rim, and a white letter on it ('Nothing' for
-- a plain disc, a folder's "something inside changed"; @!@ is drawn as a
-- bar and a dot). 'Nothing' for a size that cannot be drawn.
badgeImage :: Maybe Char -> RGB -> Int -> Maybe Image
badgeImage mc col d
  | d <= 0 || d * d > maxVecRasterPixels = Nothing
  | otherwise = do
      sc <- either (const Nothing) Just (parseSvg defaultSvgEnv { seResolve = const Nothing } (BC.pack svg))
      fst <$> rasterVec sc (0, 0, 64, 64) d d
  where
    white = "#FFFFFF"
    svg = svgDoc "" $ case mc of
      Nothing -> circle 32 32 20 [("fill", hex col), ("stroke", white), ("stroke-width", "6")]
      Just '!' -> circle 32 32 28 [("fill", hex col), ("stroke", white), ("stroke-width", "5")]
                  ++ strokeP white 7 "M32 17L32 35" ++ circle 32 46 4.2 [("fill", white)]
      Just c -> circle 32 32 28 [("fill", hex col), ("stroke", white), ("stroke-width", "5")]
                ++ strokeP white 6.5 (strokeText 5 32 32 [c])

-- | The icon rasterised at exactly @w × h@ RGBA pixels on a transparent
-- background, its aspect ratio kept and the picture centred. 'Nothing' for
-- a non-positive or over-large size.
iconImage :: IconKind -> Int -> Int -> Maybe Image
iconImage k w h
  | w <= 0 || h <= 0 || w * h > maxVecRasterPixels = Nothing
  | otherwise = do
      sc <- iconScene k
      let b = scBounds sc
          (vw, vh) = vecDims (rectW b, rectH b)
          -- Device pixels per virtual unit, uniform: the picture fits the box.
          k' = min (fromIntegral w / fromIntegral vw) (fromIntegral h / fromIntegral vh) :: Double
          cw = round (fromIntegral w / k') :: Int
          ch = round (fromIntegral h / k') :: Int
          cx = negate ((cw - vw) `div` 2)
          cy = negate ((ch - vh) `div` 2)
      fst <$> rasterVec sc (cx, cy, cw, ch) w h
