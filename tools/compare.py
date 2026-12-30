"""Paired real-PTY measurements for the shared text editor path (Linux).

Time through the terminal's synchronized frame-end marker, then reconstruct
the VT screen outside the timed interval. Check file bytes after every run.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import select
import statistics
import subprocess
import tempfile
import time
import pty_session as pty

ROOT = Path(__file__).resolve().parents[1]
REF = Path(os.environ.get("REFERENCE", ROOT.parent/"cmedit-haskell")).resolve()
FRAME = b"\x1b[?2026l"
BINS = {"Haskell": REF/"cmedit", "Rust": ROOT/"cmedit"}

def until_frame(session, start, want):
    deadline = time.monotonic()+20
    buf = bytearray()
    while time.monotonic()<deadline:
        if not select.select([session.fd],[],[],0.5)[0]:
            continue
        buf.extend(os.read(session.fd,65536))
        if FRAME not in buf:
            continue
        finished = time.perf_counter_ns()
        session.screen.feed(bytes(buf))
        buf.clear()
        if want(session.screen):
            return (finished-start)/1e6
    raise RuntimeError(f"Missing screen update for {pty.BINARY}\n{session.screen.text()}")

def measure_key(session, data, want):
    start=time.perf_counter_ns()
    session.send(data)
    return until_frame(session,start,want)

def rss(session):
    fields={}
    for row in Path(f"/proc/{session.pid}/status").read_text().splitlines():
        if row.startswith(("VmRSS:","VmHWM:")):
            name,kib,_=row.split()
            fields[name[:-1]]=int(kib)/1024
    return fields

def percentile(values,frac):
    return sorted(values)[math.ceil(len(values)*frac)-1]

def run(exe,filename,body,keys):
    pty.BINARY=str(exe)
    with tempfile.TemporaryDirectory(prefix="cm-edit-bench-") as home:
        path=Path(home)/filename
        path.write_bytes(body)
        start=time.perf_counter_ns()
        s=pty.Session(home,[str(path)],rows=40,cols=120)
        try:
            opened=until_frame(s,start,lambda screen:screen.has("BENCHMARK") and screen.has("Quit"))
            memory=rss(s)
            samples=[]
            # One long-lived editing session, one key per rendered frame.
            for i in range(keys):
                latency=measure_key(s,b"x",lambda screen:screen.cy==1 and screen.cx==i+1)
                samples.append(latency)
            assert s.screen.text().splitlines()[1].startswith("x"*keys+"BENCHMARK")
            save=measure_key(s,b"\x13",lambda screen:screen.has("Saved"))
            assert path.read_bytes()==b"x"*keys+body
            peak=rss(s)["VmHWM"]
            s.send(b"\x11")
            assert s.wait_exit(4) and s.status==0
            return dict(open_ms=opened,open_rss_mib=memory["VmRSS"],
                        type_p50_ms=statistics.median(samples),
                        type_p95_ms=percentile(samples,0.95),type_p99_ms=percentile(samples,0.99),
                        save_ms=save,peak_rss_mib=peak)
        finally:
            s.close()

def workloads(short_lines=False):
    yield "small.txt", b"BENCHMARK sample text\n"*120
    yield "source.js", b"BENCHMARK\n"+(b"const color = 'green'; // a short line of code\n"*6000)
    yield "wide.js", b"BENCHMARK\n"+((b"const k = obj.prop || 0; "*120+b"\n")*80)
    yield "large.txt", b"BENCHMARK\n"+(b"ABCDEFG "*15+b"0123456\n")*(8*1024)
    yield "eight-mib.log", b"BENCHMARK\n"+(b"ABCDEFG "*15+b"0123456\n")*(64*1024)
    if short_lines:
        import format_fixtures
        yield "readings.txt", b"BENCHMARK\n"+format_fixtures.short_lines()

def describe(path, *, archived=False):
    # An archived release may live outside a checkout or under the new
    # repository. Its current parent directory cannot identify that build.
    return {"version":subprocess.check_output([path,"--version"],text=True).strip(),
            "binary_sha256":hashlib.sha256(path.read_bytes()).hexdigest(),
            "commit":None if archived else subprocess.check_output(["git","-C",path.parent,"rev-parse","HEAD"],text=True).strip(),
            "size":path.stat().st_size}

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--runs",type=int,default=5)
    parser.add_argument("--keys",type=int,default=60)
    parser.add_argument("--short-lines", action="store_true", help="also edit 3.1 million numeric lines")
    parser.add_argument("--output",type=Path)
    parser.add_argument("--previous",type=Path,help="compare a saved Rust release with the current Rust build")
    args=parser.parse_args()
    assert 0<args.keys<=90 and args.runs>0
    bins = BINS if args.previous is None else {"Previous":args.previous.resolve(), "Rust":BINS["Rust"]}
    if args.output is None:
        args.output = Path("target/previous.json" if args.previous else "target/compare.json")
    results={"runs":args.runs,"keys_per_run":args.keys,"platform":platform.platform(),
             "binaries":{k:describe(v,archived=k=="Previous") for k,v in bins.items()},"workloads":{}}
    for filename,body in workloads(args.short_lines):
        records={name:[] for name in bins}
        for i in range(args.runs):
            for name in list(bins)[::1 if i%2==0 else -1]:
                row=run(bins[name],filename,body,args.keys)
                records[name].append(row)
        print(filename,len(body),"bytes")
        medians={}
        for name,rows in records.items():
            median={key:round(statistics.median(row[key] for row in rows),4) for key in rows[0]}
            print(name, median,flush=True)
            medians[name]=median
        results["workloads"][filename]={"bytes":len(body),"fixture_sha256":hashlib.sha256(body).hexdigest(),
                                       "medians":medians,"samples":records}
        args.output.write_text(json.dumps(results,indent=2)+"\n")

if __name__=="__main__":
    main()
