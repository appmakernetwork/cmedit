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
ref = Path(os.getenv("REFERENCE", "../cmedit-haskell")).resolve()
fixtures = root / "fixtures"
bench = ref / "docs/plans/bench/docx"
ours = Path("target/release/examples/docxcheck").resolve()
flags = "LambdaCase OverloadedStrings BangPatterns TupleSections ScopedTypeVariables MultiWayIf RecordWildCards NamedFieldPuns"


def reference_program():
    """Ask the same painter for selectable glyphs as well as its layout dump.

    Keep the original comparison and reference checkout intact. The additional
    output records the actual selection bounds, not a second set of font metrics.
    """
    source = (bench / "DocLayoutCheck.hs").read_text()
    include = "import Cmedit.DocLayoutTypes"
    dump = "    BB.writeFile out js"
    if source.count(include) != 1 or source.count(dump) != 1:
        raise SystemExit("DocLayoutCheck changed. Check the selection trace adapter.")
    trace = r'''
    -- The interactive painter knows the section totals when layout is done.
    let completed = penv { peSectPages = \s -> Just (length [() | c <- sts, psSect c == s]) }
    withFile (out ++ ".glyphs") WriteMode $ \h ->
      withFile (out ++ ".copy") WriteMode $ \copied ->
       forM_ (zip [1::Int ..] layouts) $ \(i, pl) -> do
        let glyphs = snd (paintPage completed dm pl)
            -- The original moves the baseline with a script's ink.
            -- Also compute the user's requested reading order, changing only
            -- the baseline of small glyphs in a shared physical line band.
            band g | odd (G.pgDir g) = (G.pgDir g, G.pgX0 g, G.pgX1 g)
                   | otherwise = (G.pgDir g, G.pgTop g, G.pgBot g)
            mainSizes = M.fromListWith max [(band g, (G.pgSize g, G.pgBase g)) | g <- glyphs]
            attach g = case M.lookup (band g) mainSizes of
              Just (size, base) | G.pgSize g == twip64ToPt (ptToTwip64 (0.58 * size)) -> g { G.pgBase = base }
              _ -> g
            w = twip64ToPt (layW pl)
            hgt = twip64ToPt (layH pl)
            regions = [(0,0,1,1), (0,0,0.5,1), (0.5,0,1,1), (0,0,1,0.25),
                       (0.18,0.32,0.85,0.72), (0.05,0.88,0.95,1)]
        forM_ (zip [0::Int ..] regions) $ \(j,(x,y,u,v)) -> do
          let selected = Pdf.pdfGlyphsIn (Rect (x*w) (y*hgt) (u*w) (v*hgt)) glyphs
              result gs = [intercalate "," (map (show . fromEnum) (T.unpack (Pdf.pdfGlyphsText gs))),
                  intercalate "," [showFFloat (Just 3) z "" | Rect a b c d <- Pdf.pdfGlyphRects gs, z <- [a,b,c,d]]]
          hPutStrLn copied (intercalate "\t" ([show i, show j] ++ result selected ++ result (map attach selected)))
        forM_ glyphs $ \g ->
          hPutStrLn h (intercalate "\t" ([show i, show (G.pgDir g),
            intercalate "," (map (show . fromEnum) (T.unpack (G.pgText g)))]
            ++ map (\v -> showFFloat (Just 3) v "")
              [G.pgX0 g, G.pgX1 g, G.pgTop g, G.pgBot g]))
'''
    # The upstream raster harness deliberately passes no section counts.
    # Leave that measurement alone. Render a second version after the
    # same section totals used in the interactive selection check arrive.
    save = "      r <- try (BS.writeFile (dir </> name) (encodePng img))"
    if source.count(save) != 1:
        raise SystemExit("DocLayoutCheck changed. Check the section-page adapter.")
    completed = r'''      when (takeBaseName path == "t1_fields_page") $ do
        let ready = pe { peSectPages = \s -> Just (length [() | c <- sts, psSect c == s]) }
            (finished, _) = renderScene opts (fst (paintPage ready dm pl))
        BS.writeFile (dir </> ("complete-" ++ name)) (encodePng finished)
'''
    source = source.replace(save, completed + save)
    path = root / "DocLayoutCheck.hs"
    path.write_text(source.replace(include, include + "\nimport qualified Cmedit.PageGlyph as G\nimport qualified Cmedit.Pdf as Pdf\nimport Cmedit.Geom (Rect(..))")
                    .replace(dump, dump + trace))
    return path


def create():
    (root / "obj").mkdir(exist_ok=True, parents=True)
    (root / "hs").mkdir(exist_ok=True, parents=True)
    sp.run([sys.executable, bench / "gen_docx.py", fixtures], check=True, stdout=sp.DEVNULL)
    sp.run(["cc", "-O2", "-c", ref / "cbits/cmedit_term.c", "-o", root / "term.o"], check=True)
    sp.run(["ghc", "-O1", "-j4", "-threaded", "-isrc", "-iplatform/posix",
            *["-X" + flag for flag in flags.split()], "-outputdir", root / "obj",
            root / "term.o", reference_program(), "-o", root / "reference"], cwd=ref, check=True)
    for doc in sorted(fixtures.glob("*.docx")):
        name = root / "hs" / doc.stem
        name.mkdir(exist_ok=True)
        for old in name.glob("complete-page-*.png"):
            old.unlink()
        with (name / "run.log").open("w") as log:
            sp.run([root / "reference", "--dump", name.with_suffix(".json"), "--pages-dir", name,
                    "--dpi", "96", doc], check=True, stderr=log, stdout=log, timeout=90)


def draw(files, directory=root):
    # A bounded refusal in the reader must not reuse a previous run's trace.
    for doc in files:
        for ext in (".tsv", ".glyphs", ".copy"):
            (directory / "rs" / (doc.stem + ext)).unlink(missing_ok=True)
    sp.run([ours, directory / "rs", *files], check=True, env=dict(os.environ, DOCX_PNG="1", DOCX_COPY="1"))


def glyphs(path):
    result = Counter()
    with path.open() as f:
        for line in f:
            pg, orientation, scalars, *bounds = line.rstrip("\n").split("\t")
            if len(bounds) != 4:
                raise ValueError(f"Invalid glyph trace in {path}")
            result[(int(pg), int(orientation), scalars, *[round(float(v), 1) for v in bounds])] += 1
    return result


def regions(path):
    records = {}
    for line in path.read_text().splitlines():
        pg, region, *vals = line.split("\t")
        key = (int(pg), int(region))
        if key in records:
            raise ValueError(f"Duplicate selection in {path}")
        records[key] = [(text, tuple(round(float(c), 1) for c in boxes.split(",") if c))
                        for text, boxes in zip(vals[::2], vals[1::2], strict=True)]
    return records


def copies(ref, dst, pages):
    hs = regions(ref.with_suffix(".json.copy"))
    rs = regions(dst.with_suffix(".copy"))
    expected = {(i, region) for i in range(1, pages+1) for region in range(6)}
    if hs.keys() != expected or rs.keys() != expected:
        raise SystemExit(f"{ref.name} missing selection regions")
    same = 0
    for key in sorted(expected):
        original, with_scripts = hs[key]
        actual, = rs[key]
        if actual == original:
            same += 1
        if actual != with_scripts:
            raise SystemExit(f"{ref.name} selection {key} differs in text or highlight bounds")
    return len(hs), same


def score(stem, images=True, directory=root):
    ref = directory / "hs" / stem
    dst = directory / "rs" / stem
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
            if stem == "t1_fields_page":
                with Image.open(ref / ("complete-" + pair[0].name)) as completed:
                    expected = np.asarray(completed.convert("RGB"), dtype=np.int32)
                if expected.shape != b.shape or np.any(np.sum((expected-b)**2, axis=2) > 3 * (255 * 0.15) ** 2):
                    raise SystemExit(f"Wrong completed section count on page {i}")
                print(f"Section fields page {i} matched after pagination ({n} pixels over tolerance while pending)")
            changed += n
            size = a.shape[0] * a.shape[1]
            pixels += size
            worst = max(worst, 100 * n / size)
    before = glyphs(ref.with_suffix(".json.glyphs"))
    actual = glyphs(dst.with_suffix(".glyphs"))
    return [stem, len(pages), len(sizes), str(dims), want.total(), words.total(), overlap,
            "%.2f" % (100*overlap / max(1, want.total())), "%.4f" % (100*changed / max(1, pixels)),
            "%.4f" % worst, before.total(), actual.total(), (before & actual).total(),
            *copies(ref, dst, len(pages))]


def compare(files, images=True):
    rows = [score(f.stem, images) for f in files]
    with (root / "parity.tsv").open("w") as f:
        writer = csv.writer(f, delimiter="\t", lineterminator="\n")
        writer.writerow(["fixture", "pages_HS", "pages_RS", "dimensions", "words_HS", "words_RS", "exact_boxes_at_0.1pt",
                         "matched_pct", "changed_pct", "worst_page_pct",
                         "glyphs_HS", "glyphs_RS", "selection_boxes_at_0.1pt",
                         "copy_regions", "unmodified_reference_copies"])
        writer.writerows(rows)
    for row in rows:
        print("\t".join(map(str, row)))
    print("Page counts and sizes", sum(row[3] == "True" for row in rows), "/", len(rows))
    print("Matching word positions", sum(row[6] for row in rows), "/", sum(row[4] for row in rows))
    print("Matching glyph selections", sum(row[12] for row in rows), "/", sum(row[10] for row in rows))
    print("Copy text and highlights", sum(r[14] for r in rows), "match directly,",
          sum(r[13]-r[14] for r in rows), "match with scripts on their source line")
    if images:
        print("Every page within 1% different pixels", sum(row[3] == "True" and float(row[9]) < 1. for row in rows), "/", len(rows))
    if not rows or not all(row[3] == "True" for row in rows):
        raise SystemExit(1)
    if any(r[4] != r[5] or r[4] != r[6] or r[10] != r[11] or r[10] != r[12] for r in rows):
        raise SystemExit("DOCX word layout or selection bounds changed")
    if images and any(float(row[9]) >= 1. for row in rows):
        raise SystemExit("DOCX raster difference reached 1% on at least one page")


if __name__ == "__main__":
    if "--reuse" not in sys.argv:
        create()
    files = sorted(fixtures.glob("*.docx"))
    if "--score" not in sys.argv:
        draw(files)
    compare(files, "--layout" not in sys.argv)
