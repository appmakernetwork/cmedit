"""Cross-check the visible screen, cursor, history counts, modes and replies."""
from pathlib import Path
import random,sys,subprocess

rng=random.Random(0xC046)
captures=Path("tests/fixtures/vt")
def cases(n):
    for p in sorted(captures.glob("*.bin")):
        b=p.read_bytes()
        for i in range(1,11):
            yield 24,80,b[:len(b)*i//10]
    seqs=["\t","\b","\r\n","\n","\r","\x1b7","\x1b8","\x1bM","\x1bE","\x1bD","\x1b(0","\x1b(B"]
    seqs+=["\x1b["+s for s in ["2;4r","r","?1h","?1l","?2004h","?2004l","?25l","?25h","?1004h","?1004l",
        "0m","1;42m","6n","5n","c",">c","?u",">5u","<u","?2004$p","?1049h","?1049l","?6h","?6l",
        "1;1H","3;3H","9;19H","3J","J","1J","2J","K","1K","2K","s","u","?7h","?7l","4h","4l"]]
    seqs+=["\x1b["+n+c for n in ("","2","6") for c in "ABCDEFGLMPSTX@ade"]
    seqs+=["abc","uvwxyz","1234567890","  ","中文","🦀","á","\r\nhello"," world"]*5
    for _ in range(n):
        yield rng.randrange(4,14),rng.randrange(6,31),''.join(rng.choices(seqs,k=24)).encode()

def verify(cases, graphics=False):
    wire=''.join(f"{r} {c} "+' '.join(map(str,data))+"\n" for r,c,data in cases).encode()
    def run(*cmd):
        rows=subprocess.run(cmd,input=wire,stdout=subprocess.PIPE,check=True).stdout.splitlines()
        assert len(rows)==len(cases)
        return rows
    def describe(row):
        info,body,replies,*layers=row.split(b"|")
        return info.decode(),repr(''.join(chr(int(x)) for x in body.split(b",") if x)),replies[:70],layers[:2]
    hs=run("target/hs-oracle","vtgfx" if graphics else "vt")
    rs=run("target/release/examples/vt_trace",*(["--graphics"] if graphics else []))
    errors=[i for i,(a,b) in enumerate(zip(hs,rs)) if a!=b]
    if errors:
        if graphics:
            Path("target/vt-mismatch.bin").write_bytes(cases[errors[0]][2])
        for i in errors[:5]:
            print(i,repr(cases[i])[:260])
            print("Haskell",str(describe(hs[i]))[:380])
            print("Rust   ",str(describe(rs[i]))[:380])
        sys.exit(f"{len(errors)} mismatches in {len(hs)} VT traces")
    if graphics:
        print(f"{len(hs):,} VT graphics traces matched, including picture hashes and three scroll offsets")
    else:
        print(f"{len(hs):,} VT traces matched, including ten prefixes of each of five recorded programs")
if __name__=="__main__":
    verify(list(cases(int(sys.argv[1]) if len(sys.argv)>1 else 500)))
