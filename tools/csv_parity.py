"""Load the same tabular files through the Haskell and Rust readers."""
from io import StringIO
import csv
import random
import subprocess
import sys

# Includes the parser examples and the tolerated stray closing-quote case in Spec.hs.
fixtures = ['a,b,c','a,b,c\n1,2,3','','\n','a','a,',',a',',,',
            '"quoted",b','"with,delim",b','"with\nnewline",b',
            '"doubled""quote",b','"unterminated','"",x','a\r\nb','a\rb','a\n\nb','x,y\n','x,y\n\n',
            '"a""","b"','ragged,row\nshort','one\ntwo,three,four','测,试\n😀,x','  spaced  ,  cells  ',
            '"multi\nline\ncell",z','tab\tinside,b','"stray"tail,b','"a""','"a"""x,y']
inputs=[(',',t) for t in fixtures]
inputs.extend([(';','a;b\n"q;q";c'), ('\t','a\tb\n"q\tq"\tc'), ('|','a|b|"c"')])
rng=random.Random(260713)
for _ in range(int(sys.argv[1]) if len(sys.argv)>1 else 1000):
    sep=rng.choice([',','\t',';','|'])
    text=StringIO(newline="")
    writer=csv.writer(text,delimiter=sep,quoting=rng.choice([csv.QUOTE_MINIMAL,csv.QUOTE_ALL]),lineterminator="\r\n")
    for _ in range(rng.randrange(1,8)):
        writer.writerow([''.join(rng.choices(" abc\t界λ123\u0301🙂,\";|\r\n",k=rng.randrange(0,15)))
                         for _ in range(rng.randrange(1,8))])
    inputs.append((sep,text.getvalue()))

errors=0
for start in range(0,len(inputs),256):
    batch=inputs[start:start+256]
    data=''.join(' '.join(map(str,map(ord,sep+text)))+'\n' for sep,text in batch).encode()
    def parse(*cmd):
        return subprocess.run(cmd,input=data,stdout=subprocess.PIPE,check=True).stdout.splitlines()
    hs=parse("target/hs-oracle","csv")
    rs=parse("target/release/examples/csv_trace")
    assert len(hs)==len(rs)==len(batch)
    for source,a,b in zip(batch,hs,rs):
        if a!=b:
            if errors<4:print("Input",repr(source)[:190],"\nHaskell",a[:240],"\nRust   ",b[:240])
            errors+=1
if errors:sys.exit(f"{errors} mismatches in {len(inputs)} files")
print(f"Matched fields, row heights and column widths for {len(inputs):,} tabular files")
