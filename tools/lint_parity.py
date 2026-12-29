"""Cross-check six linter formats and terminal compiler messages."""
import random
import subprocess
import sys

rng=random.Random(41387)
def cases(n):
    yield 0, "foo.py:3:8: F401 [*] 'os' imported but unused\nfoo.py:10:1: E999 SyntaxError: invalid syntax"
    yield 1, "C:\\work\\f.py:12:3: F821 undefined name"
    yield 2, " /p.js\n  12:3   warning  'y' is never used.  @typescript-eslint/no-unused-vars\n  1:1   error  Parsing error: Unexpected token )"
    yield 3, "a.scss:4:5: Unexpected thing (unit-no-unknown) [error]"
    yield 4, "  /path/foo.py:12:5 - error: Something wrong (reportGeneralTypeIssues)"
    yield 5, "-:5:3: note: minor thing [SC2086]"
    yield 6, '  File "src/f.py", line 12, in f\n    x()\nValueError: x\nsrc/main.c:5: warning: hi\napp.hs:(3,2)-(8,4): error: [GHC-123]\n    • Missing function'
    for _ in range(n):
        tool=rng.randrange(7)
        lines=[]
        for _ in range(rng.randint(1,4)):
            p=rng.choice(["a.py","src/λ.c","A.ts","./B.hs","app.js","abc","17.2"])
            a,b=rng.randrange(80),rng.randrange(60)
            w=rng.choice(["error","warning","note","information","unknown"])
            msg=rng.choice(["failed","oops here","中é","thing  with  gap","a (b)","!!!","SyntaxError: bad"])
            key=rng.choice(["E999","E971","F821","E2","Q","W123","warning:"])
            forms=[f"{p}:{a}:{b}: {key} {msg}",f"{p}:{a}:{b}: {w}: {msg} [SC133]",
              f"{p}:{a}:{b}: {msg} (unit) [{w}]",f"  {p}:{a}:{b} - {w}: {msg} (reportUnused)",
              f"  {a}:{b}   {w}  {msg}  rule-a",f"{p}({a},{b}): {w}: {msg}",
              f"{w}[E4001]: {msg}\n --> {p}:{a}:{b}",f"{p}:{a}: {msg}",f"   {msg}",f"{p}:{a}:{b}-{b+1}: error: {msg}",
              f'C:\\work:{a}:{b}: F401 [*] {msg}', f'  File "{p}", line {a}, in f\n    x()\nException: {msg}']
            lines.append(rng.choice(forms+[forms[[0,0,4,2,3,1,5][tool]]]*4))
        yield tool,"\n".join(lines)

data=list(cases(int(sys.argv[1]) if len(sys.argv)>1 else 600))
wire="".join(str(i)+" "+" ".join(str(ord(c)) for c in text)+"\n" for i,text in data).encode()
def run(*cmd):
    lines=subprocess.run(cmd,input=wire,check=True,capture_output=True).stdout.splitlines()
    assert len(lines)==len(data)
    return lines
hs=run("target/hs-oracle","lint")
rs=run("target/release/examples/lint_trace")
diff=[i for i in range(len(data)) if hs[i]!=rs[i]]
for i in diff[:3]:
    print(i,repr(data[i]),hs[i][:260],rs[i][:260])
if diff:
    sys.exit(f"{len(diff)} differences in {len(data)} inputs")
print(f"{len(data):,} diagnostic inputs matched across six linters and terminal output")
