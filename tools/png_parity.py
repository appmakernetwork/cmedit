"""Compare the original PNG stress sets on one core and on the default CPU set."""
from pathlib import Path
import argparse
import os
import re
import shutil
import subprocess
import sys

root = Path("target/png")
reference = Path(os.environ.get("REFERENCE", "../cmedit-haskell"))
haskell = Path("target/images/hs-decode")
rust = Path("target/release/examples/image_decode")
counts = {"extra": 312, "par": 33, "big": 11}


def hashes(command, paths):
    env = dict(os.environ)
    for name in ("FRAMES", "IMAGE_RAW", "IMAGE_SCALE", "IMAGE_RGBA_DIR"):
        env.pop(name, None)
    result = []
    for i in range(0, len(paths), 16):
        batch = paths[i:i+16]
        p = subprocess.run([*command, *batch], text=True, env=env, capture_output=True, timeout=90)
        if p.returncode:
            raise RuntimeError(f"{command}: {p.stdout[-180:]} {p.stderr[:180]}")
        matches = re.findall(r"^(.+?): .*RGBA FNV-1a ([0-9a-f]{16})$", p.stdout, re.M)
        assert [name for name, _ in matches] == list(map(str, batch))
        result.extend(value for _, value in matches)
    return result


def check(generate):
    root.mkdir(parents=True, exist_ok=True)
    if generate:
        subprocess.run([sys.executable, "-BI", reference/"docs/plans/bench/gen_png_sets.py", root],
                       check=True, timeout=300)
    serial = hasattr(os, "sched_getaffinity") and shutil.which("taskset")
    rows = ["collection\tfixture\tfnv1a"]
    for name, expected in counts.items():
        files = sorted((root/("fable-"+name)).glob("*.png"))
        assert len(files) == expected, name
        want = hashes([haskell], files)
        got = hashes([rust], files)
        if serial:
            one = hashes(["taskset", "-c", str(min(os.sched_getaffinity(0))), rust], files)
            assert one == got, f"Single-core mismatch for {name}"
        for path, ref, actual in zip(files, want, got, strict=True):
            assert ref == actual, (path, ref, actual)
            rows.append(f"{name}\t{path.name}\t{actual}")
        print(f"PNG {name}: {len(files)} matching RGBA hashes" + (" on one and multiple cores" if serial else ""))
    (root/"parity.tsv").write_text("\n".join(rows)+"\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reuse", action="store_true", help="use earlier generated PNG sets")
    check(not parser.parse_args().reuse)
