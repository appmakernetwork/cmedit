"""Compare caret movement, selection and viewport offsets through raw terminal keys.

Each session varies the geometry, tab stops, indentation, wrapping, gutters,
scrollbars and syntax. The two trace binaries answer clipboard requests with
their own internal copies. No system clipboard or user file is touched.
"""
import argparse
from pathlib import Path
import random
import subprocess


ARROWS = [f"\x1b[{c}" for c in "ABCDHF"]
MODIFIED = [f"\x1b[1;{m}{c}" for m in (2, 5, 6) for c in "ABCDHF"]
PAGES = [f"\x1b[{k};{m}~" for k in (5, 6) for m in (1, 2)]
WORDS = ["", "  ab", "\tλ", "界", "cafe\u0301", "\t", "()", "❤️", "\t_𐍈",
         "α", "   ", "çç Ç", "🌏𐍈 test", "a//", "😀", "  # ok"]
EXTENSIONS = "py sql hs html css js json cfg toml md ftl j2".split()
FIELDS = ("line column anchor-line anchor-column dirty overwrite undo redo desired "
          "top left wrap numbers width height text clipboard").split()


def paste(text):
    return "\x1b[200~" + text + "\x1b[201~"


def cases(count, rng):
    yield "@6 13 4 0 1 1 0 1 1 a.md", [
        paste("one two three\nsecond\nthird"), "\x1b[1;5A", "\x1b[1;7B", "\x1b[5~"]
    yield "@12 10 4 1 1 1 0 1 1 a.py", [paste("alpha betax"), "\t", "\x1a", "\x19"]
    yield "@24 35 4 0 1 1 1 1 0 a.j2", ["\u0300", "\x1b[H", " ", "\x1b[A", "\x01", "\x1b[B"]
    yield "@6 9 8 1 1 0 0 1 1 a.js", [
        paste("a\nshort\n0123456789abcdef"), "\x1b[1;5A", "\x03", "\x19", "\x1d", "\t"]
    yield "@12 18 4 0 1 0 0 1 1 a.hs", [
        paste("0123 4567 89ab cdef ghij"), "\x1bz", "\x1bz", "\x01", "\x18", "\x16"]
    for _ in range(count):
        rows = rng.choice([6, 8, 13, 24, 40])
        cols = rng.choice([12, 19, 21, 35, 65, 100])
        tab = rng.choice([2, 3, 4, 8, 16])
        flags = " ".join(str(rng.randrange(2)) for _ in range(6))
        path = "sample." + rng.choice(EXTENSIONS)
        header = f"@{rows} {cols} {tab} {flags} {path}"
        lines = ["".join(rng.choices(WORDS, k=rng.randint(1, 6))) for _ in range(rng.randint(1, 12))]
        keys = [paste("\n".join(lines))]
        # Bias this suite towards viewing and scrolling. The general
        # clipboard replay covers mixed deletions and whole-line cuts.
        alphabet = ARROWS * 2 + MODIFIED + PAGES * 2 + [
            "\x1bz", "\x1bl", "\x1f", "\x1b[47;5u", "\x1a", "\x19", "\x01", "\x03", "\x16",
            "\x1b[2~", "\x1b[Z", "\x1b[13;2u", "\x1b", "\x1d", "\t", "\t", "\r", "\r",
            "a", "界", "😀", " ", "\u0301", "α", "_", "é"]
        keys.extend(rng.choices(alphabet, k=rng.randint(25, 70)))
        yield header, keys


def wire(header, keys):
    return header + "\n" + "".join(" ".join(map(str, key.encode())) + "\n" for key in keys)


def fields(record):
    meta, text, clip = record.split("|")
    return [*meta.split(), text, clip]


def check(batch):
    data = "".join(wire(*case) for case in batch)

    def trace(exe):
        return subprocess.run([exe, "viewport"], input=data, text=True, check=True,
                              stdout=subprocess.PIPE).stdout.splitlines()

    hs = trace("target/hs-oracle")
    rs = trace("target/release/examples/trace")
    assert len(hs) == len(rs) == sum(len(keys) for _, keys in batch)
    i = 0
    for header, keys in batch:
        for j, key in enumerate(keys):
            if hs[i] != rs[i]:
                replay = Path("target/viewport-divergence.keys")
                replay.write_text(wire(header, keys[:j+1]))
                print(header, "step", j + 1, repr(key))
                for name, a, b in zip(FIELDS, fields(hs[i]), fields(rs[i]), strict=True):
                    if a != b:
                        print(name, "Haskell", a[:130], "Rust", b[:130])
                raise SystemExit(f"Mismatch. Replay {replay} with the viewport argument.")
            i += 1
    return i


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("sessions", nargs="?", type=int, default=200)
    cli.add_argument("--seed", type=lambda x: int(x, 0), default=0x378BA67)
    args = cli.parse_args()
    if args.sessions < 0:
        cli.error("sessions must be non-negative")
    matched = sessions = 0
    batch = []
    for case in cases(args.sessions, random.Random(args.seed)):
        batch.append(case)
        sessions += 1
        if len(batch) == 32:
            matched += check(batch)
            batch.clear()
    if batch:
        matched += check(batch)
    print(f"Matched {matched:,} viewport and editing states in {sessions:,} sessions, seed {args.seed:#x}")
