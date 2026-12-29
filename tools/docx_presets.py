"""Extract CMeDit's declarative DrawingML guide/command tables.
Only the source data is retained. All adjustment, guide and path evaluation
is implemented by the Rust reader. Run from the Rust repository root.
"""
from pathlib import Path
import os
import subprocess

ref = Path(os.getenv("REFERENCE", "../cmedit-haskell")).resolve()
root = Path("target/docx/guide-export").resolve()
root.mkdir(exist_ok=True, parents=True)
source = (ref / "src/Cmedit/DocxPreset.hs").read_text()
source = source[:source.index("module Cmedit.DocxPreset")] + "module Main where\n" + source[source.index("import Data.Char"):]
source += r'''
main :: IO ()
main = mapM_ output (M.toAscList presetTable)
  where
    v' (GvLit n) = show n
    v' (GvRef ref) = T.unpack ref
    point (GeomPt x y) = [v' x,v' y]
    cmd (PcMove a) = "M" : point a
    cmd (PcLine a) = "L" : point a
    cmd (PcQuad a b) = "Q" : point a ++ point b
    cmd (PcCubic a b c) = "C" : point a ++ point b ++ point c
    cmd (PcArc a b c d) = "A" : map v' [a,b,c,d]
    cmd PcClose = ["Z"]
    record (PresetPath w h fill stroke cmds) =
      unwords ([show w, show h, drop 2 (show fill), if stroke then "1" else "0"] ++ concatMap cmd cmds)
    output (name, PresetDef adj gd ps box) = do
      let joins = foldr (\a r -> a ++ ";" ++ r) ""
          tr = case box of Nothing -> ""; Just (a,b,c,d) -> unwords (map v' [a,b,c,d])
          av = joins [T.unpack k ++ " " ++ show n | (k,n) <- adj]
          gs = joins [T.unpack k ++ " " ++ T.unpack f | Guide k f <- gd]
      putStrLn (T.unpack name ++ "\t" ++ av ++ "\t" ++ gs ++ "\t" ++ tr ++ "\t" ++ joins (map record ps))
'''
(root / "export.hs").write_text(source)
subprocess.run(["ghc", "-O0", "-j4", "-isrc", "-XLambdaCase", "-XOverloadedStrings", "-XBangPatterns", "-XTupleSections", "-XScopedTypeVariables", "-XMultiWayIf", "-XRecordWildCards", "-XNamedFieldPuns", "-outputdir", root, root / "export.hs",
                "-o", root / "export"], cwd=ref, check=True)
data = subprocess.check_output([root / "export"])
assert len(data.splitlines()) == 130
Path("assets/docx-presets.txt").write_bytes(data)
