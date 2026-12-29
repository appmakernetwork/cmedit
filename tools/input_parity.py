"""Compare physical terminal events with the original input decoder.

The Rust trace also replays each packet in single-byte fragments. Only
well-formed requests common to both terminals belong here. Additional
protocol extensions and intentionally rejected input live in src/input.rs.
"""
import itertools
from pathlib import Path
import subprocess
import sys


def events():
    chars = [chr(c) for c in range(128)] + list("éα界☂😀𐍈\u0301")
    yield from chars
    for c in chars:
        if c not in "\x1bO[":
            yield "\x1b" + c
    for final in "ABCDHFZIOPQRS":
        yield "\x1b[" + final
    for final in "ABCDHFPQRS":
        yield "\x1bO" + final
    for mods in (*range(1, 17), 65, 66, 69, 70, 129, 133):
        for final in "ABCDHFPQRS":
            yield f"\x1b[1;{mods}{final}"
        for n in (*range(26), 99):
            yield f"\x1b[{n};{mods}~"
        for n in itertools.chain(map(ord, chars), range(57399, 57428), [0x10FFFF, 0x110000]):
            yield f"\x1b[{n};{mods}u"
            yield f"\x1b[27;{mods};{n}~"
    for button, (x, y), final in itertools.product(
            range(256), [(1, 1), (121, 54), (8160, 32768)], "Mm"):
        yield f"\x1b[<{button};{x};{y}{final}"
    for paste in ["", "two\r\nlines", "α界😀", "\x1b[20", "\x1b[<0;4;15M", "\t\x00\x1b["]:
        yield "\x1b[200~" + paste + "\x1b[201~"
    yield from ("\x1b[?1u", "\x1b[?1;2R", "\x1b[?62;22c", "\x1b[?1016;2$y",
                "\x1b[4;480;800t", "\x1b[6;20;9t", "\x1b_Gi=31;OK\x1b\\",
                "\x1b]11;rgb:3333/3333/3333\x1b\\", "\x1bP>|kitty(0.41.1)\x1b\\")


def main():
    rows = [s.encode() for s in events()]
    payload = "".join(" ".join(map(str, raw)) + "\n" for raw in rows).encode()

    def run(binary):
        args = [Path("target") / binary, "input"]
        result = subprocess.check_output(args, input=payload).decode().splitlines()
        if len(result) != len(rows):
            raise ValueError(f"{binary} returned {len(result)} events for {len(rows)} packets")
        return result

    ref, port = run("hs-oracle"), run("release/examples/trace")
    failures = [(raw, r, p) for raw, r, p in zip(rows, ref, port) if r != p]
    if failures:
        for raw, r, p in failures[:12]:
            print(f"{raw!r} Haskell={r} Rust={p}", file=sys.stderr)
        raise SystemExit(f"{len(failures)} of {len(rows)} terminal events differed")
    print(f"{len(rows):,} terminal events matched, including single-byte delivery")


if __name__ == "__main__":
    main()
