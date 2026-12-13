"""Compare terminal widths, clipping, cursor positions and word wrapping."""
from collections import Counter
import random
import subprocess
import sys

HS = "target/hs-width"
RS = "target/release/examples/width_trace"
SCALARS = 0x110000 - 0x800
PROPERTIES = ("width", "combining", "invisible", "first glyph", "next glyph",
              "first UI glyph", "next UI glyph", "text advance")


def scalars():
    hs, rs = (subprocess.check_output([exe, "scalars"]) for exe in (HS, RS))
    assert len(hs) == len(rs) == SCALARS * len(PROPERTIES)
    if hs != rs:
        index = next(i for i, (a, b) in enumerate(zip(hs, rs)) if a != b)
        n, p = divmod(index, len(PROPERTIES))
        code = n if n < 0xd800 else n + 0x800
        sys.exit(f"U+{code:04X} {PROPERTIES[p]} Haskell={hs[index]} Rust={rs[index]}")
    print(f"Matched {len(PROPERTIES)} width properties for all {SCALARS:,} Unicode scalars")


def cases(count):
    # Include the reference suite's special cases as well as combinations that
    # cross a rope leaf and the 1,024-character display checkpoints.
    for text in ("", "\tx", "abc", "ℹ️x", "e\u0301x", "abe\u0301cd", "a\u200bb",
                 "ab汉字汉字", "汉字汉字", "\u0301xy", "字\u0301\u0302 a b\t👩‍💻",
                 "a\x85bca", "a\u2028bca", "a\u2029bca", "x\x1b字\x7f\t"):
        for w in (0, 1, 2, 3, 4, 5, 6, 10):
            yield 4, w, len(text), w, text
    for n in (1023, 1024, 1025, 4096, 8192):
        yield 8, 79, n, n, "x" * 1023 + "\u0301" * 3 + "界a\tλ😀 " * 1500
    rng = random.Random(0xC0ED17)
    alphabet = ("a b\txyé\u0301\u0302λ📌界\x1b\x01\x7f\x85\u00a0\u200b\u200d"
                "\u2028\u2029\u3000\u2061\ufe0f\ufeff\u20dd\U000e0100")
    for _ in range(count):
        text = "".join(rng.choices(alphabet, k=rng.randrange(96)))
        yield (rng.randint(1, 12), rng.randint(1, 50), rng.randint(0, len(text)),
               rng.randrange(130), text)


def geometry(count):
    lines = list(cases(count))
    wire = "".join(" ".join(map(str, (tab, w, cur, x, *map(ord, s)))) + "\n"
                   for tab, w, cur, x, s in lines).encode("ascii")
    hs, rs = (subprocess.check_output([exe], input=wire).splitlines() for exe in (HS, RS))
    assert len(hs) == len(rs) == len(lines)
    errors = Counter()
    for case, a, b in zip(lines, hs, rs):
        if a == b:
            continue
        left, right = a.split(maxsplit=7), b.split(maxsplit=7)
        for label, original, result in zip(("cells", "prefix", "suffix", "offset",
                                           "cursor", "display", "column", "wrap"), left, right):
            if original != result:
                if errors[label] < 2:
                    print(label, ascii(case)[:240], original[:80], result[:80])
                errors[label] += 1
    if errors:
        sys.exit(f"Geometry mismatches in {len(lines):,} samples: {dict(errors)}")
    print(f"{len(lines):,} lines matched for clipping, cursor geometry and wrapping")


if __name__ == "__main__":
    scalars()
    geometry(int(sys.argv[1]) if len(sys.argv) == 2 else 500)
