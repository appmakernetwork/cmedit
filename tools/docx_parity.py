"""Compare layout and paint with the original editor on its public fixtures.
Use the sibling repository read-only. Regenerate inputs and both outputs in target/.
"""
from collections import Counter
from pathlib import Path
import csv
import json
import os
import subprocess as sp
import sys

import numpy as np
from PIL import Image

root = Path("target/docx").resolve()
ref = Path(os.getenv("REFERENCE", "../cmedit")).resolve()
fixtures = root / "fixtures"
bench = ref / "docs/plans/bench/docx"
ours = Path("target/release/examples/docxcheck").resolve()
flags = "LambdaCase OverloadedStrings BangPatterns TupleSections ScopedTypeVariables MultiWayIf RecordWildCards NamedFieldPuns"


def create():
    (root / "obj").mkdir(exist_ok=True, parents=True)
    (root / "hs").mkdir(exist_ok=True, parents=True)
    sp.run([sys.executable, bench / "gen_docx.py", fixtures], check=True, stdout=sp.DEVNULL)
    sp.run(["cc", "-O2", "-c", ref / "cbits/cmedit_term.c", "-o", root / "term.o"], check=True)
    sp.run(["ghc", "-O1", "-j4", "-threaded", "-isrc", "-iplatform/posix",
            *["-X" + flag for flag in flags.split()], "-outputdir", root / "obj",
            root / "term.o", bench / "DocLayoutCheck.hs", "-o", root / "reference"], cwd=ref, check=True)
    for doc in sorted(fixtures.glob("*.docx")):
        name = root / "hs" / doc.stem
        name.mkdir(exist_ok=True)
        with (name / "run.log").open("w") as log:
            sp.run([root / "reference", "--dump", name.with_suffix(".json"), "--pages-dir", name,
                    "--dpi", "96", doc], check=True, stderr=log, stdout=log, timeout=90)


def draw(files):
    # A bounded refusal in the reader must not reuse a previous run's trace.
    for doc in files:
        (root / "rs" / (doc.stem + ".tsv")).unlink(missing_ok=True)
    sp.run([ours, root / "rs", *files], check=True, env=dict(os.environ, DOCX_PNG="1"))


def score(stem, images=True):
    ref = root / "hs" / stem
    dst = root / "rs" / stem
    pages = json.loads(ref.with_suffix(".json").read_text())["pages"]
    words = Counter()
    sizes = []
    equations = {}
    for s in dst.with_suffix(".tsv").read_text().splitlines():
        cells = s.split("\t")
        if cells[0] == "@":
            sizes.append(tuple(map(float, cells[2:4])))
        elif cells[0] == "@eq":
            equations[(int(cells[1]), int(cells[2]))] = tuple(map(float, cells[3:]))
        elif len(cells) == 6:
            words[(int(cells[0]), cells[5], *[round(float(x), 1) for x in cells[1:5]])] += 1
    if stem == "t25_math_omml":
        # The reference excludes equation symbols from its prose dump but
        # reports each equation rectangle. Other fixtures may also exclude
        # charts, so this assertion is specific to the equation fixture.
        expected = {(i, j): box for i, page in enumerate(pages, 1)
                    for j, box in enumerate(page["exclude"], 1)}
        if set(expected) != set(equations) or len(expected) != 4:
            raise SystemExit(f"{stem} expected four equations, got {equations}")
        for key, box in expected.items():
            actual = equations[key]
            if len(actual) != 4 or not all(abs(a-b) <= .01 for a, b in zip(actual, box)):
                raise SystemExit(f"{stem} equation {key} expected {box}, got {actual}")
        print("Equation placement matched all four reference rectangles within 0.01 pt")
    want = Counter((i, w["text"], *[round(w[x], 1) for x in ("x0", "x1", "top", "bot")])
                   for i, page in enumerate(pages, 1) for line in page["lines"] for w in line["words"])
    overlap = (want & words).total()
    pixels = 0
    changed = 0
    worst = 0.
    dims = len(sizes) == len(pages) and all(
        abs(x - p["w"]) < 0.01 and abs(y - p["h"]) < 0.01 for (x, y), p in zip(sizes, pages))
    if dims and images:
        for i in range(1, len(pages) + 1):
            pair = [ref / ("page-%0*d.png" % (len(str(len(pages))),i)), dst / f"page-{i}.png"]
            a,b = [np.asarray(Image.open(image).convert("RGB"), "int16") for image in pair]
            if a.shape != b.shape:
                dims = False
                break
            # Same colour-distance criterion as svg_icons.py.
            diff = (a - b).astype("int32")
            n = np.count_nonzero(np.sum(diff * diff, axis=2) > 3 * (255 * 0.15) ** 2)
            changed += n
            size = a.shape[0] * a.shape[1]
            pixels += size
            worst = max(worst, 100 * n / size)
    return [stem, len(pages), len(sizes), str(dims), want.total(), words.total(), overlap,
            "%.2f" % (100*overlap / max(1, want.total())), "%.4f" % (100*changed / max(1, pixels)),
            "%.4f" % worst]


def compare(files, images=True):
    rows = [score(f.stem, images) for f in files]
    with (root / "parity.tsv").open("w") as f:
        writer = csv.writer(f, delimiter="\t", lineterminator="\n")
        writer.writerow(["fixture", "pages_HS", "pages_RS", "dimensions", "words_HS", "words_RS", "exact_boxes_at_0.1pt",
                         "matched_pct", "changed_pct", "worst_page_pct"])
        writer.writerows(rows)
    for row in rows:
        print("\t".join(map(str, row)))
    print("Page counts and sizes", sum(row[3] == "True" for row in rows), "/", len(rows))
    print("Matching word positions", sum(row[6] for row in rows), "/", sum(row[4] for row in rows))
    if images:
        print("Every page within 1% different pixels", sum(row[3] == "True" and float(row[9]) < 1. for row in rows), "/", len(rows))
    if not rows or not all(row[3] == "True" for row in rows):
        raise SystemExit(1)
    if images and any(float(row[9]) >= 1. for row in rows):
        raise SystemExit("DOCX raster difference reached 1% on at least one page")


if __name__ == "__main__":
    if "--reuse" not in sys.argv:
        create()
    files = sorted(fixtures.glob("*.docx"))
    if "--score" not in sys.argv:
        draw(files)
    compare(files, "--layout" not in sys.argv)
