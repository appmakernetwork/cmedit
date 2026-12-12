"""Exercise shared first/last-cell workflows on the upstream CSV fixture."""
import csv
import itertools
import json
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time
from compare import BINS, REF, measure_key, until_frame, rss
import pty_session as pty

def measure(exe, template):
    pty.BINARY=str(exe)
    with tempfile.TemporaryDirectory(prefix="cm-csv-") as home:
        data=Path(home)/"big.csv"
        shutil.copyfile(template,data)
        start=time.perf_counter_ns()
        s=pty.Session(home,[str(data)],rows=40,cols=120)
        try:
            elapsed=until_frame(s,start,lambda screen:screen.has("Cell A1") and screen.has("TABLE"))
            info=rss(s)
            times={}
            for label,nav in (("first",b"\x1b[B"),("last",b"\x1b[1;5F")):
                measure_key(s,nav,lambda screen:screen.has("Cell A2" if label=="first" else "Cell L"))
                samples=[]
                for i in range(25):
                    samples.append(measure_key(s,b"X",lambda screen:screen.has("X"*min(i+1,2))))
                times[label+"_p50_ms"]=statistics.median(samples)
                times[label+"_p95_ms"]=sorted(samples)[23]
                if label=="first":measure_key(s,b"\x1b",lambda screen:not screen.has("XXXXX"))
            save=measure_key(s,b"\x13",lambda screen:screen.has("Saved"))
            peak=rss(s)["VmHWM"]
            s.send(b"\x11")
            assert s.wait_exit(8) and s.status==0
            with template.open(newline="") as inp,data.open(newline="") as out:
                differences=0
                for before,after in itertools.zip_longest(csv.reader(inp),csv.reader(out)):
                    if before!=after:
                        assert before and after and before[:11]==after[:11] and after[11]=="X"*25
                        differences+=1
                assert differences==1 and after[11]=="X"*25
            return {"open_ms":elapsed,"open_rss_mib":info["VmRSS"],**times,"save_ms":save,"peak_rss_mib":peak}
        finally:
            s.close()

if __name__=="__main__":
    with tempfile.TemporaryDirectory() as tmp:
        template=Path(tmp)/"big.csv"
        subprocess.run(["python3",str(REF/"docs/plans/bench/gen_csv.py"),str(template),str(32*1024*1024)],check=True)
        values={}
        for name in ("Rust","Haskell"):
            values[name]=measure(BINS[name],template)
            print(name,values[name],flush=True)
        Path("target/table-bench.json").write_text(json.dumps(values,indent=2)+"\n")
