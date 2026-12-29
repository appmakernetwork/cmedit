#!/usr/bin/env python3
"""Reproduce the Word parser inputs from the reference checkout.

Only regeneration needs GHC. The Rust suite uses the bundled bytes in memory.
Keep even the broken ZIPs intact. Never open the hostile files in an office
application, or resolve a part name as a filesystem path.
"""

import argparse
import io
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import zipfile
import zlib

DEST = Path("tests/data/docx")
BUILD = Path(os.environ.get("CMEDIT_ORIGINAL_BUILD", "target"))
TARGET = BUILD / "docx-oracle"

# Run the original Haskell *input builders*. Each pair names an input for
# the Rust tests and a Package expression in the corresponding local scope.
# For "dm = parseDocx (...)" also bind input_dm, to save the actual package
# without copying the XML into the tests or running the reference parser.
CASES = {
    "style": {
        "styles": "input_dm",
        "east-asian": "input_dm2",
        "plain": 'mkPkg [] [] (p "x")',
        "run-props": "mkPkg [] [] rbody",
        "par-props": "mkPkg [] [] pbody",
        "clear-tab": "input_tdm",
    },
    "numbering": {"numbering": "input_dm", "num-cycle": "input_cdm"},
    "run": {
        "hidden": "input_dm",
        "long": "input_dmL",
        "combining": "mkPkg [] [] (p comb)",
        "specials": "mkPkg [] [] specials",
        "shared": "input_dmS",
    },
    "table": {"table": "input_dm", "nested": "input_dmN", "wide": "mkPkg [] [] wide"},
    "section": {"sections": "pkg", "trailing": "input_dmE", "empty": 'mkPkg [] [] ""'},
    "field": {
        "fields": "pkg0",
        "deep": "mkPkg [] [] deep",
        "unclosed": "mkPkg [] [] unclosed",
    },
    "note": {"notes": "input_dm"},
    "object": {"objects": "pkg", "boxes": "input_dmT"},
    "objectBudget": {
        "charts": "input_dmS",
        "points": "input_dmB",
        "oversized": "input_dmH",
        "smartart": "input_dmA",
    },
    "ordinal": {
        "unknown": "pkgU",
        "choice": "pkgS",
        "controls": "input_dmW",
        "indexed": "pkgR",
    },
    "misc": {"settings": "input_dm"},
}

EXPORT = r"""
emit :: String -> T.Text -> BS.ByteString -> IO ()
emit key name bytes = do
  BS.putStr (TE.encodeUtf8 (T.pack key <> "\t" <> name <> "\t"
                           <> T.pack (show (BS.length bytes)) <> "\n"))
  BS.putStr bytes

savePackage key pkg = forM_ (pkgMembers pkg) $ \name ->
  emit key name (maybe BS.empty id (pkgRead pkg name))

styled st body = mkPkg [("word/styles.xml", stylesXml st)] [] body

-- Preserve the independent reflow text, canonical count, paragraph index
-- and exact set of XML parts to mutate, computed by the original helpers.
saveReflow path = do
  Right pkg <- loadDocx path
  let Just b = docxBodyPart pkg >>= pkgRead pkg
      (_, index, _) = docxParsIndexed b
      text = normText (reflowText b)
      count = canonicalParCount (nsEventsBytes b)
      parts = [n | n <- docxPartsToRead (pkgMembers pkg), Just x <- [pkgRead pkg n], not (BS.null x)]
      name = T.pack (reverse (takeWhile (/= '/') (reverse path)))
  unless (normText (modelText (parseDocx pkg)) == text) (error ("reference disagreement: " ++ path))
  emit "reflow" name (TE.encodeUtf8 (T.unlines
       [T.pack (show count), T.unwords (map (T.pack . show) (IM.elems index)), T.intercalate "\t" parts, text]))
"""


def math_inputs(spec):
    """Keep the seven compound OMML inputs and four-equation document intact."""
    ns = spec[spec.index("ommlNs ::") : spec.index("parseEl ::")]
    document = spec[spec.index("fixtureMathDocXml ::") :].split("\n------")[0]
    groups = re.findall(
        r"let el = mathEl \$ (T\.concat.*?\])\s+in withParsed el", spec, re.S
    )
    tags = [
        "runs",
        "scripts",
        "nary",
        "delimiters",
        "matrix",
        "alignment",
        "decorations",
    ]
    if len(groups) != len(tags):
        raise ValueError("DocxMathSpec inputs changed")
    output = '\nomml = T.concat ["<cases ", ommlNs, ">\\n"\n'
    for name, xml in zip(tags, groups):
        output += f'    , "<{name}><m:oMath>", {xml}, "</m:oMath></{name}>\\n"\n'
    return ns + document + output + '    , fixtureMathDocXml, "\\n</cases>\\n"]\n'


def parser_source(spec, math):
    imports = "import System.Environment (getArgs)\n"
    source = re.sub(
        r"^module DocxParseSpec .*", "module Main where\n" + imports, spec, flags=re.M
    )
    source += EXPORT + "\n" + math_inputs(math)

    def bind(match):
        indent, name, constructor = match.groups()
        call = {"parseDocx": "", "doc1": "mkPkg [] [] ", "withStyles": "styled "}[
            constructor
        ]
        return f"{indent}{name} = parseDocx input_{name}\n      input_{name} = {call}"

    for group, cases in CASES.items():
        body = spec.split(f"\n{group}Tests check = do\n")[1].split("\n------")[0]
        lets = re.findall(r"^  let .*(?:\n    .*)*", body, re.M)
        source += f"\nexport_{group} = do\n"
        for statement in lets:
            source += (
                re.sub(
                    r"^(  let |      )(\w+) = (parseDocx|doc1|withStyles) ",
                    bind,
                    statement,
                    flags=re.M,
                )
                + "\n"
            )
        for key, expr in cases.items():
            source += f'  savePackage "{key}" ({expr})\n'
    source += '\nmain = do\n  emit "omml" "cases.xml" (TE.encodeUtf8 omml)\n' + "".join(
        f"  export_{group}\n" for group in CASES
    )
    return source + "  getArgs >>= mapM_ saveReflow\n"


def compile_source(ref, source, target=TARGET):
    target.mkdir(exist_ok=True, parents=True)
    main, exe = target / "Main.hs", target / "export"
    main.write_text(source)
    subprocess.run(
        [
            "ghc",
            "--make",
            "-O0",
            "-threaded",
            "-j4",
            "-outputdir",
            target,
            "-o",
            exe,
            f"-i{ref}/src",
            f"-i{ref}/platform/posix",
            "-XLambdaCase",
            "-XOverloadedStrings",
            "-XBangPatterns",
            "-XTupleSections",
            "-XScopedTypeVariables",
            "-XMultiWayIf",
            "-XRecordWildCards",
            "-XNamedFieldPuns",
            main,
            ref / "cbits/cmedit_term.c",
            ref / "cbits/cmedit_gui.c",
            "-lrt",
        ],
        check=True,
    )
    return exe


def execute(ref, source, args):
    data = io.BytesIO(subprocess.check_output([compile_source(ref, source), *args]))
    result = {}
    while line := data.readline():
        key, name, size = line.decode().split("\t")
        content = data.read(int(size))
        if len(content) != int(size) or name in result.setdefault(key, {}):
            raise ValueError(f"Invalid part {key} {name}")
        result[key][name] = content
    return result


def pack(files, method=zipfile.ZIP_STORED):
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w") as zf:
        for name, content in files.items():
            zf.writestr(zipfile.ZipInfo(name), content, compress_type=method)
    return output.getvalue()


def generate(ref, root):
    scripts = ref / "docs/plans/bench/docx"
    corpus = {}
    for group, script, count in [
        ("fixtures", "gen_docx", 37),
        ("hostile", "gen_hostile", 34),
        ("fuzz", "fuzz_docx", 222),
    ]:
        args = [root / "fixtures"] if group == "fuzz" else []
        subprocess.run(
            [sys.executable, "-B", scripts / f"{script}.py", *args, root / group],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        paths = sorted((root / group).glob("*.docx"))
        if len(paths) != count:
            raise ValueError(f"Expected {count} {group}, got {len(paths)}")
        corpus.update({f"{group}/{p.name}": p.read_bytes() for p in paths})
    source = parser_source(
        (ref / "test/DocxParseSpec.hs").read_text(),
        (ref / "test/DocxMathSpec.hs").read_text(),
    )
    units = execute(ref, source, sorted((root / "fixtures").glob("*.docx")))
    yield "omml.xml", units.pop("omml")["cases.xml"]
    for name, data in units.pop("reflow").items():
        corpus["reflow/" + name] = data
    yield (
        "packages.zip",
        pack({k: pack(parts, zipfile.ZIP_DEFLATED) for k, parts in units.items()}),
    )
    # Compress across files. Most mutations differ by just a handful of bytes.
    yield "corpus.zip.zlib", zlib.compress(pack(corpus), 9)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, default=Path("../cmedit-haskell"))
    parser.add_argument("--check", action="store_true")
    options = parser.parse_args()
    TARGET.mkdir(exist_ok=True, parents=True)
    if not options.check:
        DEST.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
        for file, data in generate(options.reference, Path(tmp)):
            path = DEST / file
            if options.check:
                if path.read_bytes() != data:
                    raise SystemExit(f"{path} differs from the original inputs")
            else:
                path.write_bytes(data)
            print(f"{path}  {len(data)} bytes")
