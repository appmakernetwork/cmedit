"""Run the unmodified CMeDit JPEG conformance checks on Rust dumps."""
from pathlib import Path
import os
import re
import subprocess
import sys
from PIL import Image

photo = "Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg"
reference = Path(os.environ.get("REFERENCE", "../cmedit"))
bench = reference / "docs/plans/bench"
root = Path("target/jpeg")
decoder = Path("target/release/examples/image_decode").resolve()


def prepare():
    root.mkdir(exist_ok=True, parents=True)
    with Image.open(reference / photo) as original:
        rgb = original.convert("RGB")
        # The original generator takes a fixed 517 x 389 crop at (1500,1000).
        rgb.resize((3000, 2377)).save(root / "subject.png")
        rgb.resize((6000, 4753)).save(root / "big420.jpg", quality=90, subsampling=2)


def check():
    prepare()
    corpus = root / "corpus"
    script = bench / "jpegcheck.sh"
    with (root/"gen.log").open("w") as log:
        subprocess.run(["sh", script, "corpus", root/"subject.png", corpus],
                       check=True, stdout=log, stderr=log)
    # ImageMagick cannot interleave sampling layouts with more than ten
    # blocks per MCU. The upstream generator leaves nine zero-length files.
    files = sorted(p for p in corpus.glob("*.jpg") if p.stat().st_size)
    assert len(files) == 141, f"Expected 141 generated JPEGs, got {len(files)}. See {root}/gen.log"
    rows = ["fixture\tfull\thalf\tquarter\teighth\traw"]
    deltas = {p.name: [] for p in files}
    for mode, options in [("full", []), ("half", ["--scale", "2"]), ("quarter", ["--scale", "4"]),
                          ("eighth", ["--scale", "8"]), ("raw", ["--raw"])]:
        result = subprocess.run(["sh", script, "run", decoder, *options, *files],
                                capture_output=True, text=True, timeout=180)
        (root / (mode + ".log")).write_text(result.stdout + result.stderr)
        if result.returncode:
            print(result.stderr, file=sys.stderr)
            raise RuntimeError(f"{mode} decode differs. See {root}/{mode}.log")
        for name, err in re.findall(r"^(\S+\.jpg)\s.*?\smax\s+(\d+)", result.stdout, re.MULTILINE):
            deltas[name].append(int(err))
        print(f"JPEG {mode} passed on {len(files)} files")
    for p in files:
        errors = deltas[p.name]
        assert errors == [0]*5, (p.name, errors)
        rows.append("\t".join([p.name, *map(str, errors)]))
    (root/"parity.tsv").write_text("\n".join(rows)+"\n")


if __name__ == "__main__":
    if sys.argv[1:] == ["--prepare"]:
        prepare()
    else:
        check()
