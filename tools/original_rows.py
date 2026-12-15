#!/usr/bin/env python3
"""Export the 250 seeded and 25 screen cases in RenderCacheSpec.hs.

Run from the Rust checkout. Only the generator needs the Haskell checkout.
The checked-in data uses decimal Unicode scalars, zero-based columns and
the same colour and attribute numbers as the Rust VT reader.
"""
import argparse
from pathlib import Path
import subprocess

DEST = Path("tests/original/rows.tsv")
OUTPUT = Path("target/row-oracle")

# Run the original generator and both reference functions, replacing only
# the check/reporting lines. A broken upstream differential is an error.
RANDOM = r'''
            res = if got /= expected then error ("original discrepancy " ++ show cid)
                  else encode fullLine tabw showWS i0 d0 dMin winW useRunsB
                         runs msel selEOL ovRaw dgRaw links expected
        in (res, st16)
      lastMaybe [] = Nothing
      lastMaybe xs = Just (last xs)
      runAll cid st
        | cid >= 250 = pure ()
        | otherwise = let (r, st') = oneCase cid st in putStrLn r >> runAll (cid+1) st'
  runAll 0 0x42cafe0042

'''
FIXED = r'''
      if got /= sanRef then error ("original discrepancy " ++ nm)
      else putStrLn (encode ln 4 showWS 0 0 left tw 0 [] msel selEOL [] [] links sanRef)
'''
HELPERS = r'''
colour :: Color -> Int
colour (ColorRGB r g b) = 16777216 + fromIntegral r * 65536 + fromIntegral g * 256 + fromIntegral b
colour (Color256 i) = fromIntegral i + 1
colour c = index c [ Default, Black, Red, Green, Yellow, Blue, Magenta, Cyan, White
                   , BrightBlack, BrightRed, BrightGreen, BrightYellow, BrightBlue
                   , BrightMagenta, BrightCyan, BrightWhite ]
index v vs = fromMaybe (error "unexpected fixture value") (elemIndex v vs)
num = intercalate "," . map (show :: Int -> String)
codes = map fromEnum . T.unpack
flag a = sum [ bit | (mask, bit) <- [(attrBold,1), (attrDim,2), (attrItalic,4),
       (attrUnderline,8), (attrReverse,32), (attrStrike,128), (attrUndercurl,256)], hasAttr mask a ]
encode ln tab ws start d0 left w mode runs sel eol finds diags links cells =
  intercalate "\t" [ num [tab,fromEnum ws,start,d0,left,w,mode,fromEnum eol], num (codes ln)
                   , pair (maybe [] (:[]) sel), num (concatMap run runs), pair finds, pair diags
                   , intercalate " " [num [a,b] ++ "," ++ T.unpack url | (a,b,url) <- links]
                   , intercalate " " (map cell cells) ]
  where
    pair pairs = num (concatMap (\(a,b) -> [a,b]) pairs)
    run (TokRun n tok) = [n,index tok [TkText,TkKeyword,TkString,TkComment,TkNumber,TkFunction,TkType,TkPunct]]
    urls = [url | (_,_,url) <- links]
    cell c | c == blankCell = "_"
           | otherwise = let s = cellStyle c in num
               ([fromEnum (cellChar c),colour (styleFg s),colour (styleBg s),flag (styleAttr s)
                ,colour (styleUl s),maybe 0 (\u -> 1+index u urls) (cellLink c)] ++ codes (cellComb c))
main = randomizedDirectWriteVsReference unused >> directWriteVsExpandLineCellsOracle unused
  where unused _ _ = error "missed a case"
'''


def source(spec):
    def section(start, end):
        i = spec.index(start)
        return spec[i:spec.index(end, i)]

    imports = section("import Control.Monad", "renderCacheSpec ::")
    return (
        "module Main where\nimport Data.List (elemIndex, intercalate)\n"
        + imports
        + section("mkDoc ::", "-- A. Theme")
        + section("nextRng ::", "            res = if got == expected").replace(
            "(Either String (), Word64)", "(String, Word64)"
        )
        + RANDOM
        + section("directWriteVsExpandLineCellsOracle ::", '      check ("directWrite vs')
        + FIXED
        + section("  where\n    sanitizeRow ::", "-- D. Cache-hit")
        + HELPERS
    )


def export(ref):
    OUTPUT.mkdir(exist_ok=True, parents=True)
    main = OUTPUT / "Rows.hs"
    main.write_text(source((ref / "test/RenderCacheSpec.hs").read_text()))
    exe = OUTPUT / "rows"
    subprocess.run([
        "ghc", "--make", "-O0", "-threaded", "-j4", "-outputdir", OUTPUT, "-o", exe,
        f"-i{ref}/src", f"-i{ref}/platform/posix", "-XLambdaCase", "-XOverloadedStrings",
        "-XBangPatterns", "-XTupleSections", "-XScopedTypeVariables", "-XMultiWayIf",
        "-XRecordWildCards", "-XNamedFieldPuns", main, ref / "cbits/cmedit_term.c",
        ref / "cbits/cmedit_gui.c", "-lrt",
    ], check=True)
    rows = subprocess.check_output([exe], text=True).splitlines()
    if len(rows) != 275 or any(len(row.split("\t")) != 8 for row in rows):
        raise ValueError("Unexpected RenderCacheSpec cases")
    # Rows with empty windows need an explicit last field.
    return "".join(row + ("-" if row.endswith("\t") else "") + "\n" for row in rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, default=Path("../cmedit"))
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    data = export(args.reference)
    if args.check:
        if DEST.read_text() != data:
            raise SystemExit(f"{DEST} differs from RenderCacheSpec")
    else:
        DEST.write_text(data)
