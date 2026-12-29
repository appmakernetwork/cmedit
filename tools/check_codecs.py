"""Check the paired decoder measurements without importing an image library."""
from pathlib import Path
import argparse
import hashlib
import json
import math
import os
import statistics

CASES = {
    "JPEG": [
        ("photo-420.jpg", "Photo 4:2:0"), ("photo-444.jpg", "Photo 4:4:4"),
        ("photo-prog.jpg", "Progressive"), ("big420.jpg", "28 MP at ¼", 4),
        ("big420.jpg", "28 MP full"),
    ],
    "PNG": [
        ("photo.png", "RGB photo"), ("photo-16.png", "16-bit grey"),
        ("photo-interlaced.png", "Interlaced"), ("screen.png", "Screen"),
        ("noise.png", "Noise"),
    ],
    "GIF": [("photo.gif", "Still"), ("anim.gif", "24 frames")],
    "WebP": [
        ("photo-lossless.webp", "Lossless"), ("photo-lossy.webp", "Lossy"),
        ("screen-lossless.webp", "UI lossless"), ("screen-lossy-alpha.webp", "UI + alpha"),
    ],
    "JPEG XL": [
        ("photo-modular.jxl", "Photo modular"), ("photo-vardct.jxl", "Photo VarDCT"),
        ("screen-modular.jxl", "UI modular"), ("screen-vardct.jxl", "UI VarDCT"),
    ],
}
LARGE = [("ring-l.jxl", "Rings 4096²"), ("pills-l.jxl", "Pills 4096²")]
LABELS = ("Rust", "Haskell")
METRICS = ("decode_ms", "peak_rss_mib")


def plans(large, png_only=False):
    for fmt, cases in CASES.items():
        if png_only:
            if fmt != "PNG":
                continue
            cases = cases + [("photo-gray.png", "Grey"), ("photo-pal.png", "Indexed")]
        for name, label, *scale in cases + (LARGE if large and fmt == "JPEG XL" else []):
            if name == "big420.jpg":
                path = Path("target/jpeg") / name
            elif (name, label) in LARGE:
                path = Path("/usr/share/backgrounds/gnome") / name
            else:
                path = Path("target/images/fixtures") / name
            yield fmt, label, path, scale[0] if scale else 1


def digest(path):
    with path.open("rb") as fp:
        return hashlib.file_digest(fp, "sha256").hexdigest()


def validate(item, runs, labels=LABELS):
    hashes = set()
    summaries = {}
    assert set(item["samples"]) == set(labels)
    for lang in labels:
        row = item["samples"][lang]
        assert len(row) == runs and runs > 0
        for value in row:
            assert value["frames"] == item["frames"]
            assert all(math.isfinite(value[k]) and value[k] > 0 for k in METRICS)
            assert len(bytes.fromhex(value["fnv1a"])) == 8
            hashes.add(value["fnv1a"])
        summaries[lang] = {metric: statistics.median(s[metric] for s in row) for metric in METRICS}
    assert len(hashes) == 1, (item["file"], hashes)
    return summaries


def results(directory, binaries=False, *, png_only=False, previous=None):
    filename = "png-bench.json" if png_only else "codec-bench.json"
    data = json.loads((directory/filename).read_text())
    rows = data["workloads"]
    expected = list(plans(data["large"], png_only))
    labels = LABELS + (("Previous",) if "Previous" in data["binaries"] else ())
    assert set(data["binaries"]) == set(labels)
    assert all(len(bytes.fromhex(value)) == 32 for value in data["binaries"].values())
    if previous is not None:
        assert digest(previous) == data["binaries"]["Previous"]
    assert len(rows) == len(expected)
    if binaries:
        for lang, exe in zip(LABELS, ("target/release/examples/image_decode", "target/images/hs-decode")):
            assert digest(Path(exe)) == data["binaries"][lang], lang
        base = Path(os.environ.get("REFERENCE", "../cmedit-haskell"))
        assert digest(base/"Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg") == data["source_sha256"]
    output = []
    for item, (fmt, label, path, den) in zip(rows, expected):
        assert (item["file"], item["scale"]) == (path.name, den)
        assert item["frames"] == (24 if path.name == "anim.gif" else 1)
        assert len(bytes.fromhex(item["sha256"])) == 32
        if binaries:
            assert digest(path) == item["sha256"] and path.stat().st_size == item["bytes"]
        values = validate(item, data["runs"], labels)
        assert item["medians"] == values
        output.append((fmt, label, [[values[lang][metric] for lang in LABELS] for metric in METRICS]))
    return data, output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path, default=Path("target"))
    parser.add_argument("--binaries", action="store_true")
    parser.add_argument("--png-only", action="store_true", help="check the seven PNG workloads in png-bench.json")
    parser.add_argument("--previous", type=Path, help="verify the saved earlier Rust executable too")
    opts = parser.parse_args()
    data, rows = results(opts.directory, opts.binaries, png_only=opts.png_only, previous=opts.previous)
    for fmt, label, ((ms, other), (rss, reference)) in rows:
        print(f"| {fmt} | {label} | {ms:.2f} / {other:.2f} | {rss:.2f} / {reference:.2f} |")
    for k, metric in enumerate(METRICS):
        wins = sum(row[k][0] < row[k][1] for _, _, row in rows)
        print(f"{metric} lower on {wins} of {len(rows)} workloads")
