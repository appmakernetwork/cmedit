"""Exercise the PDF image reader with upstream's generated corpus and thresholds."""
from pathlib import Path
import subprocess
import tempfile
import os
import sys

import numpy as np
from pdf_parity import reference

bench = Path(os.getenv("REFERENCE", "../cmedit-haskell")).resolve() / "docs/plans/bench"
directory = Path("target/pdf-images").resolve()
reader = Path("target/release/examples/pdfimagecheck").resolve()
if "--generate" in sys.argv:
    subprocess.run(["sh", bench / "pdfimagecheck.sh", "corpus", directory], check=True)
hs = Path("target/pdfimage-hs/adapter").resolve()
reference("PdfImageCheck.hs", hs)
rows = []
matched = 0
comparisons = 0
for pdf in sorted(directory.glob("*.pdf")):
    with tempfile.TemporaryDirectory() as root:
        path = Path(root)
        (path / "ours").mkdir()
        with (path / "list").open("w") as out:
            subprocess.run(["pdfimages", "-list", pdf], stdout=out, check=True)
        subprocess.run(["pdfimages", "-png", pdf, path / "p"], check=True)
        with (path / "ours.log").open("w") as out:
            subprocess.run([reader, pdf, path / "ours"], stdout=out, timeout=20, check=True)
        (path / "hs").mkdir()
        subprocess.run([hs, pdf, path / "hs"], stdout=subprocess.DEVNULL, timeout=20, check=True)
        for h in (path / "hs").iterdir():
            comparisons += 1
            a = path / "ours" / h.name
            if not a.exists():
                print(f"Missing {pdf.name} {h.name}")
                continue
            def channels(p):
                data = p.read_bytes().split(b"\n", 1)[1]
                return np.frombuffer(data, dtype=np.uint8).reshape(-1, 4)[:, :3].astype(np.int16)
            diff = np.abs(channels(a) - channels(h))
            if diff.max() <= 2:
                matched += 1
            else:
                print(f"Mismatch {pdf.name} {h.name} max={diff.max()} mean={diff.mean():.3f}")
        log = subprocess.check_output([sys.executable, "-I", bench / "pdfimagecompare.py", pdf, root], text=True)
        rows.extend(log.splitlines())
        print(log, end="", flush=True)
if not rows:
    sys.exit("Missing PDF image fixtures")
ok = sum("  ok  " in line for line in rows)
print(f"{ok} / {len(rows)} PDF images within 2 channel levels")
print(f"{matched} / {comparisons} PDF images within two levels of Haskell")
if not comparisons or matched != comparisons or comparisons < len(rows):
    sys.exit(1)
