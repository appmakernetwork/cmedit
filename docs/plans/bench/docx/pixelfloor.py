#!/usr/bin/env python3
"""Pixel noise floor for the DOCX oracle (plan 0043 §9.1).

Renders LibreOffice's own reference PDFs through CMeDit's PDF page stack
(Cmedit.PdfRender + Cmedit.Raster, via docs/plans/bench/PdfRenderCheck.hs)
at the reference pages' dpi, flattened on white, one PNG per reference page:
identical geometry, so comparing these with LibreOffice's pdftocairo PNGs
(pixelcompare.py --batch REF_PAGES OUT_PAGES) measures what the rasteriser
alone costs. Comparing CMeDit's DOCX pages against these instead of the
pdftocairo pages isolates layout/geometry from rasterisation.

  pixelfloor.py PDF_RENDER_CHECK_BIN REF_DIR OUT_PAGES_DIR [--dpi 96]
"""
import argparse
import os
import subprocess
import sys

from PIL import Image


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("bin")
    ap.add_argument("ref_dir", help="lo_reference.sh output (has pdf/ and pages/)")
    ap.add_argument("out")
    ap.add_argument("--dpi", default="96")
    a = ap.parse_args(argv)
    pam_dir = os.path.join(a.out, "_pam")
    jobs = []
    pages_root = os.path.join(a.ref_dir, "pages")
    for fix in sorted(os.listdir(pages_root)):
        pdf = os.path.join(a.ref_dir, "pdf", fix + ".pdf")
        if not os.path.exists(pdf):
            continue
        os.makedirs(os.path.join(pam_dir, fix), exist_ok=True)
        for fn in sorted(os.listdir(os.path.join(pages_root, fix))):
            if not fn.endswith(".png"):
                continue
            n = int(fn[len("page-"):-len(".png")])
            jobs.append((fix, fn, f"{pdf}\t{n}\t{a.dpi}\t{os.path.join(pam_dir, fix, fn[:-4] + '.pam')}"))
    r = subprocess.run([a.bin], input="\n".join(j[2] for j in jobs) + "\n", capture_output=True, text=True)
    bad = [l for l in r.stdout.splitlines() if not l.startswith("OK")]
    for l in bad:
        print("pixelfloor:", l, file=sys.stderr)
    for fix, fn, job in jobs:
        pam = job.split("\t")[3]
        if not os.path.exists(pam):
            continue
        data = open(pam, "rb").read()
        hdr, _, pix = data.partition(b"ENDHDR\n")
        h = dict(l.split(b" ", 1) for l in hdr.split(b"\n")[1:] if b" " in l)
        w, hh = int(h[b"WIDTH"]), int(h[b"HEIGHT"])
        im = Image.frombytes("RGBA", (w, hh), pix)
        bg = Image.new("RGB", (w, hh), (255, 255, 255))
        bg.paste(im, mask=im.split()[3])
        os.makedirs(os.path.join(a.out, fix), exist_ok=True)
        bg.save(os.path.join(a.out, fix, fn))
        os.remove(pam)
    print(f"pixelfloor: {len(jobs)} pages rendered, {len(bad)} failed")
    return 0 if not bad else 1


if __name__ == "__main__":
    sys.exit(main())
