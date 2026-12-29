#!/usr/bin/env python3
"""Rebuild the small binary inputs used by the original Rust assertions.

Compile the pinned test builders in a private directory. Do not depend on
the Haskell editor binary or on installed fonts, and do not open damaged
files with a system viewer. See original_docx.py for the larger corpus.
"""

import argparse
from hashlib import sha256
import os
from pathlib import Path
import re
import subprocess
import tempfile

from original_docx import BUILD, compile_source

# The squares are controlled outlines made with FontSpec's TrueType builder.
# One font covers printable ASCII, the other only the lowercase letter a.
FONT = r"""
exportFont :: IO ()
exportFont = do
  let cffUl = buildCff "TestCFF" cffFontParts
        { cpTop = \o -> cpTop cffFontParts o <> dict [(1203, [I (-150)]), (1204, [I 70])] }
      t1Ul = BC.pack (concatMap (\l -> l ++ "\n" ++ (if l == "/isFixedPitch true def"
                         then "/UnderlinePosition -133 def\n/UnderlineThickness 47 def\n" else ""))
                     (lines t1Clear)) <> t1Cipher
      both = gposWith [("DFLT", [0]), ("latn", [1]), ("cyrl", [0])] [("kern", [1]), ("kern", [0])]
                  [(2, [pairPos1 [(1, 2, -50)]]), (2, [pairPos1 [(1, 2, -3)]])]
      replaceEnc s = unlines (map (\l -> if l == "/Encoding 256 array" then "/Encoding StandardEncoding def" else l)
                     (filter (\l -> not (any (`elem` words l) ["dup", "for"]) && l /= "readonly def") (lines s)))
      off = ttFontWithT [("OS/2",os2Table False)] ttGlyphs
      rect = simpleGlyph [[(0,0,True),(500,0,True),(500,700,True),(0,700,True)]]
      gs = [if k > 32 then rect else BS.empty | k <- [0..126::Int]]
      cmap narrow = bytes (concatMap be16 [0,1,3,1] ++ be32 12 ++ concatMap be16 [0,262,0] ++
                            [if (if narrow then c == 97 else c >= 32 && c <=126)
                             then fromIntegral c else 0 | c <- [0..255::Int]])
      kern = bytes (concatMap be16 [0,1,0,20,1,1,0,0,0,65,86,-100])
      hmtx = bytes (concat (replicate 3 (be16 500 ++ be16 0)) ++ concat (replicate 124 (be16 0)))
      font narrow = ttFontWithT [("cmap",cmap narrow),("kern",kern),("hmtx",hmtx),
                            ("post",bytes (be32 0x30000 ++ replicate 28 0))] gs
  mapM_ (uncurry BS.writeFile)
    [ ("simple.ttf",ttFont),("collection.ttc",ttc),("components.ttf",hostileComposite)
    , ("bad.cff",cffEvil),("cid.cff",cidFont),("example.cff",cffFont)
    , ("example.pfa",pfa),("example.pfb",pfb),("hex.pfa",pfaHex)
    , ("pairs.gpos",gposFixture "DFLT"),("latn.gpos",both),("tt-fuzz.ttf",ttFontFuzz)
    , ("typo.ttf",ttFontWithT [("OS/2",os2Table True),("post",postUl),("hhea",hheaGap)] ttGlyphs)
    , ("typo-off.ttf",off),("no-hhea.ttf",sfnt [0,1,0,0] [ (t,b) | (t,b)<-sfntTablesOf off, t/="hhea"])
    , ("underline.cff",cffUl),("underline.pfa",t1Ul)
    , ("kern.ttf",ttFontWithT [("GPOS",gposFixture "DFLT")] ttGlyphs)
    , ("standard.pfa",BC.pack (replaceEnc t1Clear)<>t1Cipher)
    , ("square.ttf",font False),("narrow.ttf",font True) ]
"""

PDF_IMAGE = r"""
exportPdfImage :: IO ()
exportPdfImage = do
  let rows = [ [5, 70, 1, 2924], [0, 2000, 1000], [3000], [1, 1, 64, 2934], [2561, 439] ]
      dat = BS.pack [ fromIntegral ((i * i + i `div` 3) `mod` 251) | i <- [0 .. 3000 :: Int] ]
  mapM_ (uncurry BS.writeFile)
    [ ("g3",faxG3),("g32d",faxG32D),("g4",faxG4),("cmyk.jpg",jpegCmyk),("ycck.jpg",jpegYcck)
    , ("early1.lzw",lzwEncode True dat),("early0.lzw",lzwEncode False dat) ]
  forM_ (zip [0..3::Int] [(False,False),(False,True),(True,False),(True,True)]) $ \(i,(a,e)) ->
    BS.writeFile ("mh"++show i) (mhEncode e a rows)
"""

SVG = r"""
exportSvg :: IO ()
exportSvg = mapM_ (\(i,d)->BS.writeFile ("fuzz" ++ show i ++ ".svg") d) (zip [1..3::Int] fixtures)
"""

PDF_RENDER = r"""
save :: String -> BS.ByteString -> IO ()
save name file = BS.writeFile (name ++ ".pdf") file

exportPdfRender :: IO ()
exportPdfRender = do
  BS.writeFile "../font/pdf-render.ttf" testFontBytes
  let skip _ _ = pure ()
  fontSpec' skip
  structureSpec skip
  boundsSpec skip
  intervalSpec skip
  hostileSpec skip
"""

THUMB = r"""
exportThumb :: IO ()
exportThumb = do
  let write n x = BS.writeFile (n) x
  mapM_ (uncurry write) [("prog420.jpg",fxProg420), ("prog444.jpg",fxProg444), ("adam7.png",fxAdam7),("a.gif",fxGif),("a.webp",fxWebp), ("dri420.jpg",fxDri420),("dri444.jpg",fxDri444),("driGray.jpg",fxDriGray),("driBlocks.jpg",fxDriBlocks)]
  forM_ [(40,24),(96,64),(160,120),(180,120),(96,80),(20,10),(256,192)] $ \(w,h) -> write ("smooth-"++show w++"x"++show h++".jpg") (smoothJpeg w h)
  forM_ [(20,12),(96,64),(120,80)] $ \(w,h) -> write ("smooth-"++show w++".png") (ok (encodePng w h (mkRgba w h (smooth w h))))
  write "green.jpg" (solidJpeg 40 30 green)
  write "boxed.jpg" (solidJpeg 40 30 (\_ y -> if y >= 2 && y < 28 then green 0 0 else (0, 0, 0)))
  write "lopsided.jpg" (solidJpeg 40 30 (\_ y -> if y >= 8 && y < 28 then green 0 0 else (0, 0, 0)))
  write "halves.jpg" (solidJpeg 40 30 (\x _ -> if x < 20 then (230, 20, 20) else (20, 20, 230)))
  write "split.jpg" (ok (encodeJpeg 64 32 90 (mkRgba 64 32 (\x _ -> if x < 32 then (230, 20, 20) else (20, 20, 230)))))
"""

QUICK_LOOK = r"""
exportQuickLook :: IO ()
exportQuickLook = mapM_ (uncurry BS.writeFile)
  [ ("two.pdf", pdfOf 2), ("letter.docx", docxOf), ("book.epub", epubOf True)
  , ("nocover.epub", epubOf False), ("report.odt", odtOf), ("image.png", pngOf 64 32) ]
"""


# PdfRenderSpec builds most of its documents inside the test functions.
# Export the bindings just before they go out of scope.
def pdf_render(spec):
    for anchor, names in [
        ("-- CMap parsing.", "embedded symbolic subst broken cid vert"),
        ("-- An annotation with no appearance stream", "form oc annot"),
        (
            "r <- try (evaluate (sum (map (forceScene . render fontEnv)",
            "fuzz1=fixtures!!0 fuzz2=fixtures!!1",
        ),
        ("mw <- renderTimed defaultRenderEnv cidw", "wide=cidw"),
        (
            "mm <- renderTimed defaultRenderEnv meshDoc",
            "bomb t3bomb honest masks inherit locked inl patches=meshDoc",
        ),
        ("enabled <- getRTSStatsEnabled", "bombDoc"),
    ]:
        line = "\n  " + anchor
        if spec.count(line) != 1:
            raise ValueError(f"PdfRenderSpec changed at {anchor}")
        export = ""
        for field in names.split():
            name, _, expr = field.partition("=")
            export += f'\n  save "{name}" ({expr or name})'
        if names == "bombDoc":
            export += '\n  save "ranges" (cidDoc "1 [400 800] 3 4 900 10 [300 300 300] 1 1 250")'
        spec = spec.replace(line, export + line)
    return spec


def text_inputs(spec):
    """Run Spec.hs's independent search definition and expanded lexer API."""
    literal = spec[
        spec.index("  let refMatches cs ww") : spec.index("  forM_ corpusTerms")
    ]
    lexer = spec[
        spec.index("  forM_ [SQL, Python, Markdown, HTML, JS, CSS") : spec.index(
            '      checkEq "token runs expand to lexLine"'
        )
    ]
    return (
        r"""
module Main where
import Control.Monad (forM_)
import Data.Char (toLower)
import Data.List (intercalate)
import qualified Data.Text as T
import qualified Cmedit.Search as S
import Cmedit.Syntax (Lang(..), Tok(..), lexLine, lexLineRuns, initialState)

token = \case
  TkText -> '.'; TkKeyword -> 'k'; TkType -> 't'; TkString -> 's'; TkComment -> 'c'
  TkNumber -> 'n'; TkFunction -> 'f'; TkBuiltin -> 'b'; TkDecorator -> '@'; TkTag -> 'g'
  TkAttr -> 'a'; TkHeading -> 'h'; TkEmph -> 'e'; TkStrong -> '*'; TkCode -> 'd'
  TkLink -> 'l'; TkPunct -> ':'; TkProperty -> 'p'

main = do
"""
        + literal
        + r"""
  let pairs = [(term, ln) | term <- corpusTerms, ln <- corpusLines]
  forM_ (zip [1565,1569..] pairs) $ \(i, (term, ln)) ->
    appendFile "literal.tsv" (intercalate "\t" ([show i, T.unpack term,
      T.unpack (T.replace "\t" "\\t" ln)] ++
      [show (refMatches cs ww term ln) | ww <- [False,True], cs <- [False,True]]) ++ "\n")
"""
        + lexer
        + r"""
      appendFile "lex.tsv" (intercalate "\t" [show lang, show st, map token tokens] ++ "\n")
"""
    )


def generate(reference, build, root):
    expected = dict(
        (f, digest)
        for f, _, digest, _ in (
            row.split("\t")
            for row in Path("docs/parity/inventory.tsv").read_text().splitlines()[1:]
        )
    )

    def source(filename):
        src = (reference / filename).read_bytes()
        if sha256(src).hexdigest() != expected[filename]:
            raise ValueError(f"{filename} does not match the pinned suite")
        return src.decode()

    text = root / "original"
    text.mkdir(parents=True)
    exe = compile_source(reference, text_inputs(source("test/Spec.hs")), build)
    subprocess.run([exe.resolve()], cwd=text, check=True)
    for name, dest, extra in [
        ("Font", "data/font", FONT),
        ("PdfImage", "data/pdf_image", PDF_IMAGE),
        ("PdfRender", "data/pdf_render", PDF_RENDER),
        ("Svg", "data/svg", SVG),
        ("Thumb", "fixtures/thumb", THUMB),
        ("QuickLook", "fixtures/quick_look", QUICK_LOOK),
    ]:
        spec = re.sub(
            r"^module .* where",
            "module Main where",
            source(f"test/{name}Spec.hs"),
            count=1,
            flags=re.M,
        )
        if name == "PdfRender":
            spec = pdf_render(spec)
        if name == "Svg":
            names = re.search(r'    allNames = "([^"]+)"', spec)[1].split()
            if names != Path("tests/original/svg_colors.txt").read_text().split():
                raise ValueError("SVG colour names differ from SvgSpec")
        exe = compile_source(
            reference, spec + extra + f"\nmain = export{name}\n", build
        )
        out = root / dest
        out.mkdir(parents=True, exist_ok=True)
        subprocess.run([exe.resolve()], cwd=out, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--reference", type=Path, default=Path(os.environ.get("REFERENCE", "../cmedit-haskell"))
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--check", action="store_true", help="compare without updating fixtures"
    )
    mode.add_argument(
        "--write", action="store_true", help="regenerate the checked-in inputs"
    )
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch) / "tests"
        generate(args.reference, BUILD / "input-oracle", root)
        paths = sorted(p for p in root.rglob("*") if p.is_file())
        for folder in {p.parent for p in paths}:
            dst = Path("tests") / folder.relative_to(root)
            if dst.is_dir() and folder != root / "original" and not args.write:
                old = {p.name for p in dst.iterdir() if p.name != "README.md"}
                new = {p.name for p in folder.iterdir()}
                if old != new:
                    raise ValueError(
                        f"{dst} has a different fixture set: {sorted(old ^ new)}"
                    )
        for path in paths:
            dst = Path("tests") / path.relative_to(root)
            if args.write:
                dst.parent.mkdir(exist_ok=True, parents=True)
                dst.write_bytes(path.read_bytes())
            elif path.read_bytes() != dst.read_bytes():
                raise ValueError(f"{dst} differs from the generated fixture")
        print(
            f"{len(paths)} inputs and reference tables matched, plus the SVG colour names"
            if args.check
            else f"Updated {len(paths)} inputs and reference tables"
        )


if __name__ == "__main__":
    main()
