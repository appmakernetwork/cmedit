"""Run the unmodified CMeDit JPEG conformance checks on Rust dumps."""
from pathlib import Path
import os
import re
import subprocess
import sys
import tempfile
import shutil
from PIL import Image, ImageOps

photo = "Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg"
reference = Path(os.environ.get("REFERENCE", "../cmedit-haskell"))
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


def check_strips():
    """Exercise independent row groups, including partial edges and turns."""
    corpus = root / "bands"
    corpus.mkdir(exist_ok=True, parents=True)
    with Image.open(root/"subject.png") as source:
        image = source.resize((1051, 741))
        image.save(corpus/"source.png")
        for orientation in range(1, 9):
            exif = Image.Exif()
            exif[274] = orientation
            image.save(corpus/f"turn{orientation}.jpg", quality=86, subsampling=orientation % 3,
                       exif=exif, restart_marker_blocks=23)
        for sampling in (0, 1, 2):
            image.save(corpus/f"progressive{sampling}.jpg", quality=90, subsampling=sampling,
                       progressive=True, restart_marker_rows=3)
    for i, factors in enumerate(("1x2,1x1,1x1", "2x2,1x2,2x1", "1x1,2x2,2x2",
                                 "4x1,1x1,1x1", "3x2,1x1,1x1", "4x2,1x1,1x1")):
        subprocess.run(["magick", corpus/"source.png", "-sampling-factor", factors, "-quality", "88",
                        corpus/f"mixed{i}.jpg"], check=True)
    files = sorted(corpus.glob("*.jpg"))
    serial = shutil.which("taskset") and hasattr(os, "sched_getaffinity")
    with tempfile.TemporaryDirectory(dir=root) as dst:
        for den in (1, 2, 4, 8):
            env = dict(os.environ, IMAGE_SCALE=str(den), IMAGE_RGBA_DIR=dst)
            for k in ("IMAGE_RAW", "FRAMES"):
                env.pop(k, None)
            args = [decoder, *files]
            output = subprocess.check_output(args, env=env, timeout=60)
            for path in files:
                with Image.open(path) as jpeg:
                    w, h = jpeg.size
                    jpeg.draft("RGB", (w//den, h//den))
                    jpeg.load()
                    expected = ImageOps.exif_transpose(jpeg).convert("RGBA")
                    actual = (Path(dst)/(path.name+".rgba")).read_bytes()
                    assert expected.tobytes() == actual, (path, den, expected.size)
                    assert f", {expected.width}x{expected.height},".encode() in output
            if serial:
                env.pop("IMAGE_RGBA_DIR")
                one = subprocess.check_output(["taskset", "-c", str(min(os.sched_getaffinity(0))),
                                               *args], env=env, timeout=90)
                assert [s.split(b"ms, ")[1] for s in output.splitlines()] == [
                    s.split(b"ms, ")[1] for s in one.splitlines()]
    print(f"JPEG strips passed on {len(files)} images at four scales")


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
    check_strips()


if __name__ == "__main__":
    if sys.argv[1:] == ["--prepare"]:
        prepare()
    else:
        check()
