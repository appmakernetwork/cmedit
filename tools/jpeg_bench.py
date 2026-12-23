"""Compare two Rust image_decode releases on identical JPEGs in fresh processes."""
import argparse
import json
import math
import os
from pathlib import Path
import platform
import random
import statistics
import tempfile

from check_codecs import digest, validate

LABELS = ("before", "after")
CASES = [
    ("Small photo", "small.jpg", 1),
    ("Photo 4:2:0", "photo-420.jpg", 1),
    ("Photo 4:4:4", "photo-444.jpg", 1),
    ("Progressive", "photo-prog.jpg", 1),
    ("Rotated progressive", "turned.jpg", 1),
    ("Grayscale", "photo-gray.jpg", 1),
    ("Noise 4:4:4", "noise.jpg", 1),
    ("Document samples", "photo-420.jpg", 0),
    ("28 MP full", "big420.jpg", 1),
    ("28 MP half", "big420.jpg", 2),
    ("28 MP quarter", "big420.jpg", 4),
    ("28 MP eighth", "big420.jpg", 8),
]
WALLPAPERS = [
    ("Adwaita light", "adwaita-l.jpg", 1),
    ("Adwaita dark", "adwaita-d.jpg", 1),
]
SCANS = [
    ("28 MP 4:4:4", "big444.jpg", 1),
    ("28 MP progressive", "bigprog.jpg", 1),
    ("28 MP progressive quarter", "bigprog.jpg", 4),
    ("28 MP turned progressive", "bigturn.jpg", 1),
    ("28 MP grayscale", "biggray.jpg", 1),
    ("28 MP restarts", "bigrst.jpg", 1),
    ("28 MP restarts eighth", "bigrst.jpg", 8),
]


def cases(large, scans=False):
    return CASES + SCANS*scans + WALLPAPERS*large


def generate(source, directory, scans=False):
    from PIL import Image
    with Image.open(source) as photo:
        rgb = photo.convert("RGB")
    rgb.resize((320, 253)).save(directory/"small.jpg", quality=85)
    rgb.save(directory/"photo-420.jpg", quality=90, subsampling=2)
    rgb.save(directory/"photo-444.jpg", quality=90, subsampling=0)
    rgb.save(directory/"photo-prog.jpg", quality=90, progressive=True)
    exif = Image.Exif()
    exif[274] = 6
    rgb.save(directory/"turned.jpg", quality=90, progressive=True, exif=exif)
    rgb.convert("L").save(directory/"photo-gray.jpg", quality=90)
    noise = Image.frombytes("RGB", (1024, 768), random.Random(42).randbytes(1024*768*3))
    noise.save(directory/"noise.jpg", quality=95, subsampling=0)
    big = rgb.resize((6000, 4753))
    big.save(directory/"big420.jpg", quality=90, subsampling=2)
    if scans:
        big.save(directory/"big444.jpg", quality=90, subsampling=0)
        big.save(directory/"bigprog.jpg", quality=90, progressive=True)
        big.save(directory/"bigturn.jpg", quality=90, progressive=True, exif=exif)
        big.convert("L").save(directory/"biggray.jpg", quality=90)
        big.save(directory/"bigrst.jpg", quality=90, subsampling=2, restart_marker_rows=1)


def editor_pairs(before, after, path, runs):
    from page_bench import sample
    editors = dict(zip(LABELS, (before.resolve(), after.resolve())))
    hashes = {k: digest(v) for k, v in editors.items()}
    if hashes["before"] == hashes["after"]:
        raise ValueError("Both editor binaries are identical")
    samples = {k: [] for k in LABELS}
    data = path.read_bytes()
    for i in range(runs):
        for k in (LABELS[::-1] if i % 2 else LABELS):
            samples[k].append(sample(editors[k], path.name, data))
    return dict(binaries=hashes, samples=samples)


def run(before, after, runs, before_editor, after_editor, large, scans):
    from image_compare import measure, source
    binaries = dict(zip(LABELS, (before.resolve(), after.resolve())))
    report = dict(platform=platform.platform(), cpus=sorted(os.sched_getaffinity(0)),
                  binaries={name: digest(exe) for name, exe in binaries.items()},
                  source_sha256=digest(source), runs=runs, large=large, scans=scans, workloads=[])
    if report["binaries"]["before"] == report["binaries"]["after"]:
        raise ValueError("Both decoder binaries are identical")
    with tempfile.TemporaryDirectory(prefix="cmedit-jpeg-") as home:
        generate(source, Path(home), scans)
        for index, (label, name, scale) in enumerate(cases(large, scans)):
            directory = Path(home) if (label, name, scale) not in WALLPAPERS else Path("/usr/share/backgrounds/gnome")
            path = directory/name
            item = dict(label=label, file=name, scale=scale, sha256=digest(path), frames=1,
                        samples={k: [] for k in LABELS})
            for i in range(runs):
                for key in (LABELS[::-1] if (index+i) % 2 else LABELS):
                    sample = measure(binaries[key], path, home, scale, raw=scale == 0)
                    item["samples"][key].append(sample)
            item["medians"] = validate(item, runs, LABELS)
            report["workloads"].append(item)
            print(label, "matched", flush=True)
        if before_editor:
            report["editor"] = editor_pairs(before_editor, after_editor, Path(home)/"big420.jpg", runs)
    return report


def check(report):
    expected = cases(report.get("large", False), report.get("scans", False))
    assert len(report["workloads"]) == len(expected)
    assert set(report["binaries"]) == set(LABELS)
    assert len(set(report["binaries"].values())) == 2
    for sha in [report["source_sha256"], *report["binaries"].values()]:
        assert len(bytes.fromhex(sha)) == 32
    if "editor" in report:
        editor = report["editor"]
        assert set(editor["binaries"]) == set(editor["samples"]) == set(LABELS)
        assert len(set(editor["binaries"].values())) == 2
        outputs = set()
        for label in LABELS:
            assert len(bytes.fromhex(editor["binaries"][label])) == 32
            samples = editor["samples"][label]
            assert len(samples) == report["runs"]
            for item in samples:
                assert math.isfinite(item["open_ms"]) and item["open_ms"] > 0
                assert item["peak_rss_mib"] >= item["open_rss_mib"] > 0
                assert item["peak_rss_mib"] >= item["settled_rss_mib"] > 0
                w, h = item["pixels"]
                assert 64 <= w <= 960 and 64 <= h <= 640
                assert item["transmitted"] >= w * h * 4
                assert len(bytes.fromhex(item["rgba_sha256"])) == 32
                outputs.add((tuple(item["pixels"]), item["rgba_sha256"]))
            ms = statistics.median(s["open_ms"] for s in samples)
            peak = statistics.median(s["peak_rss_mib"] for s in samples)
            print(f"First complete preview {label} {ms:.2f} ms, peak {peak:.2f} MiB")
        assert len(outputs) == 1, "First preview changed"
    files = {}
    for item, case in zip(report["workloads"], expected):
        assert (item["label"], item["file"], item["scale"]) == case
        assert len(bytes.fromhex(item["sha256"])) == 32 and item["frames"] == 1
        assert files.setdefault(item["file"], item["sha256"]) == item["sha256"]
        medians = validate(item, report["runs"], LABELS)
        assert medians == item["medians"]
        a, b = [medians[k]["decode_ms"] for k in LABELS]
        x, y = [medians[k]["peak_rss_mib"] for k in LABELS]
        print(f"| {case[0]} | {a:.2f} | {b:.2f} | {a/b:.2f}× | {x:.2f} / {y:.2f} |")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--before", type=Path, help="saved Rust image_decode binary")
    mode.add_argument("--check", type=Path, help="validate an existing report")
    p.add_argument("--after", type=Path, default=Path("target/release/examples/image_decode"))
    p.add_argument("--before-editor", type=Path, help="also compare first preview in two editors")
    p.add_argument("--after-editor", type=Path, default=Path("cmedit-rs"))
    p.add_argument("--large", action="store_true", help="include both 4096² GNOME Adwaita JPEGs")
    p.add_argument("--scans", action="store_true", help="include seven more 28 MP layouts and scan orders")
    p.add_argument("--runs", type=int, default=10)
    p.add_argument("--output", type=Path, default=Path("target/jpeg-bench.json"))
    args = p.parse_args()
    if args.check:
        check(json.loads(args.check.read_text()))
    else:
        if args.runs < 1:
            p.error("--runs must be positive")
        data = run(args.before, args.after, args.runs, args.before_editor, args.after_editor, args.large, args.scans)
        check(data)
        args.output.write_text(json.dumps(data, indent=2)+"\n")
