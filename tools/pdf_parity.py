"""Run the page and image check adapters without writing into CMeDit."""
import os
from pathlib import Path
import subprocess
import sys

ref = Path(os.getenv("REFERENCE", "../cmedit-haskell")).resolve()
bench = ref / "docs/plans/bench"
flags = "LambdaCase OverloadedStrings BangPatterns TupleSections ScopedTypeVariables MultiWayIf RecordWildCards NamedFieldPuns"
build = Path("target").resolve()


def reference(name, output, *, optimization="-O1"):
    folder = output.parent / "obj"
    folder.mkdir(parents=True, exist_ok=True)
    subprocess.run(["ghc", optimization, "-j4", "-threaded", "-isrc", "-outputdir", folder,
                    *["-X" + flag for flag in flags.split()], bench / name, "-o", output],
                   cwd=ref, check=True)


def pages():
    ours = build / "pdfcheck"
    hs = build / "pdfcheck-hs"
    reference("PdfRenderCheck.hs", hs / "driver")
    for binary, dest in [(hs / "driver", hs), (build / "release/examples/pdfcheck", ours)]:
        subprocess.run(["sh", bench / "pdfrendercheck.sh", "", dest],
                       env=dict(os.environ, PDFRENDERCHECK_BIN=str(binary)), check=True)
    failures = 0
    jobs = (ours / "jobs.txt").read_text().splitlines()
    assert len(jobs) >= len(list((bench / "pdf").glob("*.pdf"))) > 0
    with (ours / "parity.tsv").open("w") as out:
        print("file\tpage\tdifferent_pct", file=out)
        for job in jobs:
            path, page, _, filename = job.split("\t")
            a = Path(filename).with_suffix(".png")
            b = hs / "ours" / a.name
            for directory in (ours, hs):
                expected = "OK\t" + str(directory / "ours" / Path(filename).name) + "\t"
                if not any(row.startswith(expected) for row in (directory / "ours.txt").read_text().splitlines()):
                    sys.exit(f"Failed to render {path} at {directory}")
            w, h = map(int, subprocess.check_output(["identify", "-format", "%w %h", a]).split())
            r = subprocess.run(["compare", "-fuzz", "15%", "-metric", "AE", a, b, "null:"], capture_output=True)
            if r.returncode not in (0, 1):
                sys.exit(r.stderr.decode())
            pct = 100 * float(r.stderr.split()[0]) / (w * h)
            print(f"{Path(path).name}\t{page}\t{pct:.3f}", file=out)
            print(f"{Path(path).name:<20} {pct:6.3f}% mismatch")
            failures += pct > 1
    if failures:
        sys.exit(f"{failures} PDF pages exceed 1% mismatched pixels")


if __name__ == "__main__":
    pages()
