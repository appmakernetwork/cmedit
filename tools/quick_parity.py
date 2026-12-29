"""Replay streaming batches and query edits against Cmedit.QuickOpen."""
from pathlib import Path
import random
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def commands(n):
    yield "+long.txt|longer.txt"
    yield ">1"
    yield "+x"
    yield ""
    yield "+" + "|".join(f"a{i}" for i in range(1,501))
    for query in ["a","a49","a499","a",""]:
        yield "?"+query
    yield ""
    yield "+c/f/g/ConfigFile.hs|src/Editor.hs|a.bC|a_B-c|Σ/Editor.hs|İnfo|ǅx|界/中文"
    for q in ["cfg","EDI","Σ","abc","i","ǆ","中文","very long"," "]:
        yield "?"+q
    yield "+" + "xy"*260 + "/Index.txt"
    yield "?index"
    yield ""
    rng = random.Random(831137)
    pieces = ["App","SRC","src","Folder","abCd","case","Foo","file","ß","Ā","é",
              "text","Doc","dir","view","mark","work","世界","Έ","س","😀","Ι","K","ui"]
    for _ in range(n):
        paths = []
        for j in range(rng.randrange(35,180)):
            label = rng.choice(["/"," / ",". ","-","_",""]).join(
                rng.choice(pieces) for _ in range(rng.randrange(1,6)))
            paths.append(label+f"-{j}"+rng.choice([".py",".rs",".hs",".txt"]))
        k = len(paths)//2
        yield "+"+"|".join(paths[:k])
        yield ">"+str(rng.randrange(0,k))
        yield "+"+"|".join(paths[k:])
        sample = rng.choice(paths)
        q = "".join(ch for ch in sample if rng.random()<.45)
        for term in [q[:1],q[:2],q[:4],q,q[:2],"d","D","e","src","e d","never"]:
            yield "?"+term
        yield ""


def main():
    stream=list(commands(int(sys.argv[1]) if len(sys.argv)>1 else 25))
    data="\n".join(stream)+"\n"
    def run(args):
        return subprocess.check_output(args,input=data,text=True).splitlines()
    ref=run([ROOT/"target/hs-oracle","quick"])
    got=run([ROOT/"target/release/examples/picker_bench","--trace"])
    steps=[x for x in stream if x]
    assert len(ref)==len(got)==len(steps)
    for i,(expected,actual) in enumerate(zip(ref,got)):
        if expected!=actual:
            first=next((k for k,(a,b) in enumerate(zip(expected,actual)) if a!=b),
                       min(len(expected),len(actual)))
            left=max(0,first-30)
            raise SystemExit(f"Step {i+1} {steps[i][:120]!r} at character {first}: "
                             f"{expected[left:first+80]!r} vs {actual[left:first+80]!r}")
    rows=sum(line.count("|") for line in got if not line.endswith("|"))
    print(f"Quick Open: {len(steps):,} states, {rows:,} rows, identical counts, selections, scores, order and highlights")


if __name__=="__main__":
    main()
