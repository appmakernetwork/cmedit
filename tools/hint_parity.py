"""Compare all y points after hinting against the original Haskell implementation."""
import argparse
import concurrent.futures
import os
from pathlib import Path
import subprocess

ref = Path(os.getenv("REFERENCE","../cmedit-haskell")).resolve()
root = Path("target/hints").resolve()
hs = root / "reference"
rs = Path("target/release/examples/hintcheck").resolve()
flags = "LambdaCase OverloadedStrings BangPatterns TupleSections ScopedTypeVariables MultiWayIf RecordWildCards NamedFieldPuns"
sizes = [8,12,14,17,22]


def run(pair):
    font,size = pair
    args = [font, str(size)]
    if options.limit:
        args += ["0",str(options.limit - 1)]
    h = subprocess.check_output([hs, *args],timeout=40)
    r = subprocess.check_output([rs, *args],timeout=40)
    count = h.count(b"\n")
    if h == r:
        return (0 if h.startswith(b"unhinted") else count),0,0
    if h.startswith(b"unhinted") or r.startswith(b"unhinted"):
        print("hint availability",font,size,h[:10],r[:10],flush=True)
        return max(count,1),max(count,1),max(count,1)
    examples = []
    outside = 0
    for want,got in zip(h.splitlines(),r.splitlines(),strict=True):
        if want != got:
            a,b = want.split(),got.split()
            err = 65536 if a[:2]!=b[:2] or len(a)!=len(b) else max((abs(int(x)-int(y)) for x,y in zip(a[2:],b[2:])),default=0)
            examples.append((int(a[0]),err))
            outside += int(err>2)
    print(f"{font.name} {size}: {len(examples)}/{count} differ ({outside} >2/64 pixel), glyphs {examples[:5]}",flush=True)
    return count,len(examples),outside


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("fonts",nargs="*",type=Path)
    parser.add_argument("--limit",type=int,default=0)
    parser.add_argument("--sizes",nargs="+",type=float,default=sizes)
    parser.add_argument("--reuse",action="store_true")
    parser.add_argument("--all",action="store_true")
    options=parser.parse_args()
    if not options.reuse or not hs.exists():
        (root / "obj").mkdir(exist_ok=True,parents=True)
        subprocess.run(["ghc","-O1","-isrc","-iplatform/posix","-j4",*["-X"+flag for flag in flags.split()],
                        "-outputdir",root/"obj",ref/"docs/plans/bench/HintCheck.hs","-o",hs],
                       cwd=ref,check=True)
    fonts=options.fonts or sorted(Path("assets").glob("*.ttf"))
    if options.all:
        fonts += sorted(p for p in Path("/usr/share/fonts").rglob("*.ttf") if "Emoji" not in p.name)
    elif not options.fonts:
        fonts+=sorted(p for p in Path("/usr/share/fonts/truetype").rglob("*.ttf") if p.name.startswith(("Liberation","DejaVu")))
    pairs = [(f,s) for f in fonts for s in options.sizes]
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        results=list(pool.map(run,pairs))
    n,d,e=map(sum,zip(*results))
    print(f"No hint program on {sum(v[0]==0 for v in results)} font sizes")
    print(f"Identical font sizes {sum(v[1]==0 for v in results)}/{len(results)}, "
          f"identical glyphs {n-d}/{n}, outside 2/64 pixel {e}",flush=True)
    if not pairs or d:
        raise SystemExit("TrueType hinting mismatch or no fonts to compare")
