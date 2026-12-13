"""Compare retouched RGBA pixels including untouched areas and hidden RGB."""
import argparse
from collections import Counter
import os
import random
import subprocess

NAMES = ["clone", "heal", "spot", "blur", "pixelate"]


def traces(random_count, modes):
    rng = random.Random(0xC0FE)
    for mode in modes:
        if mode <= 2:
            for pattern in range(6):
                # Reversed path, integer and sub-pixel offsets, repeating a
                # segment, clipping at the picture boundary, large and thin.
                for stroke in [
                    (53, 49, 11, -120, -8, 212, 196),
                    (43, 36, 8, 53, 18, 32, 12, 108, 221, 32, 12),
                    (65, 40, 16, -75, 48, 20, 44, 21, 44, 66, 44, 330, 89),
                    (15, 15, 1, 200, -12, 0, 0, 50, 91, 120, 120),
                    (1, 13, 3, -2, 25, 4, 75),
                    (1, 1, 3, -1, -1, 4, 4),
                    (11, 17, 2, -2, 4, -80, 40, -20, 30),
                ]:
                    w, h, *data = stroke
                    yield [mode, w, h, pattern, *data]
            # Include multigrid levels that are never reached on a small dab.
            yield [mode, 130, 97, 3, 67, -232, 7, 540, 388, 709, 330]
        else:
            for pattern in range(6):
                for size in (1, 2, 7, 250):
                    yield [mode, 22, 19, pattern, size, 0, 0, 163, 143, 29, -4]
                yield [mode, 1, 2, pattern, 3, 0, 0, 0, 0, 8, 16]
                yield [mode, 3, 4, pattern, 3, 0, 0, -40, -80, -16, -48]
    for i in range(random_count):
        mode = modes[i % len(modes)]
        w, h = rng.randrange(2, 61), rng.randrange(2, 61)
        count = rng.randrange(1, 6) if mode < 3 else 2
        points = []
        for _ in range(count):
            points.extend([rng.randrange(-6, w * 8 + 6), rng.randrange(-6, h * 8 + 6)])
        dx, dy = rng.randrange(-w, w + 1) * 8, rng.randrange(-h, h + 1) * 8
        if rng.randrange(2):
            dx += rng.randrange(1, 8)
            dy -= rng.randrange(1, 8)
        yield [mode, w, h, rng.randrange(6), rng.randrange(1, 24), dx, dy, *points]


def compare(args):
    modes = list(map(NAMES.index, args.tools.split(",")))
    cases = list(traces(args.count, modes))
    lines = [" ".join(map(str, t)) for t in cases]
    wire = "".join(line + "\n" for line in lines)
    def run(cmd):
        return subprocess.check_output(cmd, input=wire, text=True).splitlines()
    rust = run([os.environ.get("CMEDIT_RETOUCH_TRACE", "target/release/examples/retouch")])
    expected = run(["target/hs-oracle", "retouch"])
    passed, failed = Counter(), Counter()
    for case, line, got, want in zip(cases, lines, rust, expected, strict=True):
        tool = NAMES[case[0]]
        if got != want:
            if failed[tool] < 2:
                print(f"{tool} replay {line}\n  Rust {got}\n  Haskell {want}")
            failed[tool] += 1
        else:
            passed[tool] += 1
    for i in modes:
        name = NAMES[i]
        print(f"{name} matched {passed[name]}/{passed[name] + failed[name]} images")
    return int(bool(failed))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("count", nargs="?", type=int, default=100)
    parser.add_argument("--tools", default=",".join(NAMES))
    raise SystemExit(compare(parser.parse_args()))
