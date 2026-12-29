"""Compare the original 17 SVG fixtures against resvg, librsvg and CMeDit.

The reference utility predates faceHinted. Give its temporary copy the
same glyph hint callback used by the reference editor.
"""
import os
from pathlib import Path
import subprocess
import sys

ref = Path(os.getenv("REFERENCE", "../cmedit-haskell")).resolve()
source = ref / "docs/plans/bench"
build = Path("target/svgcheck-hs").resolve()
build.mkdir(parents=True, exist_ok=True)
(build / "obj").mkdir(exist_ok=True)
adapter = (source / "SvgCheck.hs").read_text()
if "faceHinted" not in adapter:
    adapter = adapter.replace("glyphKerning, fontMatrix", "glyphKerning, glyphHinter, fontMatrix")
    adapter = adapter.replace("faceKern = glyphKerning f }",
                              "faceKern = glyphKerning f, faceHinted = glyphHinter f }")
temp = build / "Adapter.hs"
if not temp.exists() or temp.read_text() != adapter:
    temp.write_text(adapter)
extensions = "LambdaCase OverloadedStrings BangPatterns TupleSections ScopedTypeVariables MultiWayIf RecordWildCards NamedFieldPuns"
subprocess.run(["ghc", "-O1", "-j4", "-isrc", "-outputdir", build / "obj",
                *["-X" + x for x in extensions.split()], temp, "-o", build / "driver"],
               cwd=ref, check=True)
rust = Path("target/svgcheck").resolve()
for binary, directory in [(build / "driver", build), (Path("target/release/examples/svgcheck").resolve(), rust)]:
    subprocess.run(["sh", source / "svgcheck.sh", "", directory], check=True,
                   env=dict(os.environ, SVGCHECK_BIN=str(binary)))
failures = 0
jobs = (rust / "jobs.txt").read_text().splitlines()
if len(jobs) != len(list((source / "svg").glob("*.svg"))) or not jobs:
    sys.exit("Missing resvg fixtures")
with (rust / "parity.tsv").open("w") as out:
    print("file\tdifferent_pct\ttext", file=out)
    for job in jobs:
        p, w, h, _, key = job.split()
        name = Path(p).name
        pair = [d / "ours" / (key + ".png") for d in (rust, build)]
        for folder in rust, build:
            if not any(line.startswith("OK " + p + " ") for line in (folder / "ours.txt").read_text().splitlines()):
                sys.exit("Renderer failed on " + name)
        r = subprocess.run(["compare", "-fuzz", "15%", "-metric", "AE", *pair, "null:"], capture_output=True)
        if r.returncode not in (0, 1):
            sys.exit(r.stderr.decode())
        ae = 100 * float(r.stderr.split()[0]) / int(w) / int(h)
        text = "<text" in Path(p).read_text()
        print(f"{name}\t{ae:.3f}\t{int(text)}", file=out)
        print(f"{name:<18} {ae:6.3f}% mismatch" + (" (text)" if text else ""))
        if ae > 1:
            failures += 1
if failures:
    sys.exit(f"{failures} SVGs exceed 1% mismatched pixels")
