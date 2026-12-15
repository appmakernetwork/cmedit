"""Replay identical raw terminal events in the Haskell and Rust pure cores."""
import argparse
from pathlib import Path
import random
import subprocess
import sys

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("sessions", nargs="?", type=int, default=100)
parser.add_argument("--clipboard", action="store_true", help="include whole-line and selection clipboard keys")
parser.add_argument("--seed", type=lambda value: int(value, 0), default=0xC0ED17,
                    help="random session seed in decimal or hexadecimal (default 0xc0ed17)")
args = parser.parse_args()
if args.sessions < 0:
    parser.error("sessions must be non-negative")
SEED = args.seed
rng = random.Random(SEED)
text = list("ABx _😀€!(){}üç\u0301界.\t") * 3 + ["\r"] * 5
arrows = [f"\x1b[{c}" for c in "ABCDHF"]
modified = [f"\x1b[1;{m}{c}" for m in (2, 5, 6) for c in "ABCDHF"]
extra = ["\x1b[2~", "\x1b[3~", "\x1b[3;5~", "\x1b[Z", "\x08",
         "\x7f", "\x01", "\x1a", "\x19", "\x04", "\x1bj", "\x1b[107;6u",
         "\x1b[200~AB\r\nCD✨\x1b[201~", "\x1b[1;3A", "\x1b[1;3B", "\x1b[1;4A", "\x1b[1;4B",
         "\x1b", "\x03"]
alphabet = text + arrows * 2 + modified + extra

def wire(seq):
    return "".join(" ".join(map(str, key.encode()))+"\n" for key in seq).encode()

def trace(binary, data):
    return subprocess.run([binary], input=data, check=True, stdout=subprocess.PIPE).stdout.splitlines()

def check(sessions,offset):
    data = b"\n".join(map(wire, sessions))
    hs = trace("target/hs-oracle", data)
    rs = trace("target/release/examples/trace", data)
    assert len(hs) == len(rs) == sum(map(len, sessions))
    i = 0
    for seq in sessions:
        for j, key in enumerate(seq):
            if hs[i] != rs[i]:
                Path("target/divergence.keys").write_bytes(wire(seq[:j+1]))
                print(f"Mismatch at key {i+1+offset}: {key!r}. Replay target/divergence.keys")
                print("Last keys", repr(seq[max(0,j-14):j+1]))
                if j > 0:
                    print("Before ", hs[i-1][:250])
                print("Haskell", hs[i][:250])
                print("Rust   ", rs[i][:250])
                sys.exit(1)
            i += 1
    return i

sessions = [list("hi\rworld\x1a\x19"), list("abc\rdef")+["\x1b[1;2H","\x7f","\x1a"],
            list("\t hi\rthere")+["\x1b[1;6H","\t","\x1b[Z","\x1a"],
            list("a(b)c") + ["\x1b[D", "\x1d"]]
sessions.extend([
    list("xxAB\rCDyy\rAB\rCD") + ["\x1b[1;5H", "\x06", "A", "B", "\x1b[13;2u", "C", "D", "\r"],
    list("AB\rCD\rAB\rCD") + ["\x12", "A", "B", "\x1b[13;2u", "C", "D"] + list("\tZ\t\t\t\r\x1a\x19"),
    list("cat category cat") + ["\x1b[1;5H"] + list("\x06cat\t\t \r") + ["\x1bOR","\x1b[1;2R"],
    list("İstanbul foo bar") + list("\x12foo\tX\t\t\t\r\x1a"),
])
if args.clipboard:
    alphabet=alphabet+["\x03","\x18","\x0b"]*3
    sessions.extend([list("a\rb\x18\x1a\x19"),list("hi\rthere")+["\x1b[1;5H","\x0b","\x1a","\x19"]])
    sample = Path("tests/fixtures/cut-after-outdent.keys").read_text().splitlines()
    cut = [bytes(map(int,key.split())).decode() for key in sample]
    sessions.extend([cut[:-1] + [key, "z", "\x1a", "\x1a", "\x19", "\x19"]
                     for key in ("\x0b", "\x18")])
requested=args.sessions
count=len(sessions)+requested
offset=0
for _ in range(requested):
    sessions.append([rng.choice(alphabet) for _ in range(160)])
    if len(sessions)==256:
        offset+=check(sessions,offset)
        sessions=[]
if sessions:
    offset+=check(sessions,offset)
print(f"Matched {offset:,} state transitions in {count:,} sessions, seed {SEED:#x}")
