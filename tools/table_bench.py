"""Compare edits on the upstream CSV fixture or beside a very wide field."""
import argparse
import csv
import hashlib
import platform
import itertools
import json
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time
from compare import BINS, REF, measure_key, until_frame, rss, describe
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

def make_wide(path):
    # A single 8 MiB cell with two physical lines, wide glyphs and escaped
    # quotes. Repeated edits in its small neighbour should not rescan it.
    part = '界a""bb'.encode() * (512 * 1024)
    path.write_bytes(b'identifier,wide,last\nORIGINAL,"' + part + b'\n' + part + b'",tail\n2,x,y\n')


def wide_trial(exe, template):
    pty.BINARY = str(exe)
    with tempfile.TemporaryDirectory(prefix="cm-wide-") as home:
        data = Path(home) / "wide.csv"
        shutil.copyfile(template, data)
        start = time.perf_counter_ns()
        s = pty.Session(home, [str(data)], rows=30, cols=128)
        try:
            opened = until_frame(s, start, lambda scr: scr.has("Cell A1") and scr.has("ORIGINAL"))
            memory = rss(s)["VmRSS"]
            measure_key(s, b"\x1b[B", lambda scr: scr.has("Cell A2"))
            moves = []
            for _ in range(8):
                moves.append(measure_key(s, b"\x1b[F", lambda scr: scr.has("Cell C2")))
                moves.append(measure_key(s, b"\x1b[H", lambda scr: scr.has("Cell A2")))
            typed = []
            word = "KLMNOPQR"
            for i, key in enumerate(word):
                def shown(scr):
                    return any(word[:i+1] in line and "tail" in line for line in scr.text().splitlines())
                typed.append(measure_key(s, key.encode(), shown))
            cancel = measure_key(s, b"\x1b", lambda scr: scr.has("ORIGINAL"))
            measure_key(s, b"edited\t", lambda scr: scr.has("edited") and scr.has("Cell B2"))
            undo = measure_key(s, b"\x1a", lambda scr: scr.has("ORIGINAL"))
            redo = measure_key(s, b"\x19", lambda scr: scr.has("edited"))
            save = measure_key(s, b"\x13", lambda scr: scr.has("Saved"))
            peak = rss(s)["VmHWM"]
            s.send(b"\x11")
            assert s.wait_exit(8) and s.status == 0
            with template.open(encoding="utf-8", newline="") as source, data.open(encoding="utf-8", newline="") as output:
                expected = list(csv.reader(source))
                expected[1][0] = "edited"
                assert list(csv.reader(output)) == expected
            return {
                "open_ms": opened, "open_rss_mib": memory,
                "move_p50_ms": statistics.median(moves), "edit_p50_ms": statistics.median(typed),
                "cancel_ms": cancel, "undo_ms": undo, "redo_ms": redo,
                "save_ms": save, "peak_rss_mib": peak,
            }
        finally:
            s.close()


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--runs",type=int,default=5)
    parser.add_argument("--wide", action="store_true", help="edit beside an 8 MiB quoted cell")
    parser.add_argument("--previous", type=Path, help="compare a saved Rust release with the current one")
    parser.add_argument("--output",type=Path,default=Path("target/table-bench.json"))
    args=parser.parse_args()
    assert args.runs>0
    bins = BINS if args.previous is None else {"Previous":args.previous.resolve(), "Rust":BINS["Rust"]}
    with tempfile.TemporaryDirectory() as tmp:
        template=Path(tmp)/"big.csv"
        if args.wide:
            csv.field_size_limit(16 * 1024 * 1024)
            make_wide(template)
        else:
            subprocess.run(["python3",str(REF/"docs/plans/bench/gen_csv.py"),str(template),str(32*1024*1024)],check=True)
        with template.open(encoding="utf-8", newline="") as inp:
            rows=sum(1 for _ in csv.reader(inp))
        results={"platform":platform.platform(),"runs":args.runs,"keys_per_cell":8 if args.wide else 25,
                 "binaries":{k:describe(v, archived=k=="Previous") for k,v in bins.items()},
                 "bytes":template.stat().st_size,"rows":rows,
                 "fixture_sha256":hashlib.sha256(template.read_bytes()).hexdigest()}
        records={name:[] for name in bins}
        for run in range(args.runs):
            for name in list(bins)[::1 if run%2==0 else -1]:
                row=(wide_trial if args.wide else measure)(bins[name],template)
                records[name].append(row)
                print(run+1,name,round(row["open_ms"],2),"ms",flush=True)
        results["medians"]={}
        for name,values in records.items():
            medians={k:round(statistics.median(v[k] for v in values),4) for k in values[0]}
            results["medians"][name]=medians
            print(name,medians,flush=True)
        results["samples"]=records
        args.output.write_text(json.dumps(results,indent=2)+"\n")

if __name__=="__main__":
    main()
