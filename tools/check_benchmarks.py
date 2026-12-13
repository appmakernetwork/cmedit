"""Validate the saved paired samples and print their Markdown results table."""
from pathlib import Path
import argparse
import hashlib
import json
import math
import statistics
import csv
import subprocess
import sys
import tempfile

from compare import BINS, REF, workloads

METRICS=["open_ms","open_rss_mib","type_p50_ms","type_p95_ms","save_ms","peak_rss_mib"]
LABELS=["Small text, 2,640 B","JavaScript, 282,010 B","Wide JS, 240,090 B","1 MiB text",
        "8 MiB log","32 MiB CSV, last cell"]

def validate(item,runs,extra=()):
    for lang in BINS:
        values=item["samples"][lang]
        assert len(values)==runs and runs>0,(lang,len(values),runs)
        median=item["medians"][lang]
        assert all(set(x)==set(median).union(extra) for x in values)
        for key,reported in median.items():
            series=[v[key] for v in values]
            assert all(math.isfinite(x) and x>0 for x in series),(key,series)
            assert round(statistics.median(series),4)==reported,(key,reported,series)
        for run in values:
            assert run["peak_rss_mib"]>=run["open_rss_mib"]
            for prefix in ("type","first","last"):
                if prefix+"_p50_ms" in run:
                    assert run[prefix+"_p50_ms"]<=run[prefix+"_p95_ms"]
    return item["medians"]

def pair(row,key,digits):
    return " / ".join(f"{row[name][key]:.{digits}f}" for name in ["Rust","Haskell"])

def check(root,binaries=False):
    t=json.loads((root/"compare.json").read_text())
    tab=json.loads((root/"table-bench.json").read_text())
    assert t["platform"]==tab["platform"] and t["binaries"]==tab["binaries"]
    if binaries:
        for lang,path in BINS.items():
            assert hashlib.sha256(path.read_bytes()).hexdigest()==t["binaries"][lang]["binary_sha256"],lang
        with tempfile.TemporaryDirectory(prefix="cmedit-check-csv-") as tmp:
            fixture=Path(tmp)/"table.csv"
            subprocess.run([sys.executable,str(REF/"docs/plans/bench/gen_csv.py"),
                            str(fixture),str(32*1024*1024)],check=True,stdout=subprocess.DEVNULL)
            assert fixture.stat().st_size==tab["bytes"]
            assert hashlib.sha256(fixture.read_bytes()).hexdigest()==tab["fixture_sha256"]
            with fixture.open(newline="") as inp:
                assert sum(1 for _ in csv.reader(inp))==tab["rows"]
    items=[]
    for filename,body in workloads():
        item=t["workloads"][filename]
        assert item["bytes"]==len(body)
        assert hashlib.sha256(body).hexdigest()==item["fixture_sha256"]
        items.append(validate(item,t["runs"]))
    items.append(validate(tab,tab["runs"]))
    assert len(items)==len(LABELS)
    cells=[]
    for i,(label,row) in enumerate(zip(LABELS,items)):
        measures=[k.replace("type","last") if i==len(LABELS)-1 else k for k in METRICS]
        cells.append("| "+" | ".join([label]+[pair(row,k,3 if "_p" in k else 2) for k in measures])+" |")
    reductions=[(1-s["Rust"]["open_rss_mib"]/s["Haskell"]["open_rss_mib"])*100 for s in items]
    return cells,items,reductions

def page_results(root,binaries=False):
    from page_bench import FILES, fixtures
    # A cached DOCX can agree with its own old checksum even after a
    # reference update. Generate a fresh package for the independent check.
    if binaries:
        with tempfile.TemporaryDirectory(prefix="cmedit-check-pages-") as tmp:
            assets=dict(fixtures(Path(tmp)))
    report=json.loads((root/"page-bench.json").read_text())
    text=json.loads((root/"compare.json").read_text())
    assert report["binaries"]==text["binaries"] and report["platform"]==text["platform"]
    assert set(report["workloads"])==set(FILES)
    output=[]
    for name in FILES:
        item=report["workloads"][name]
        if binaries:
            body=assets[name]
            assert len(body)==item["bytes"] and hashlib.sha256(body).hexdigest()==item["fixture_sha256"]
        row=validate(item,report["runs"],("pixels","rgba_sha256","transmitted"))
        pixels=set()
        for lang,samples in item["samples"].items():
            assert set(row[lang])=={"open_ms","open_rss_mib","settled_rss_mib","peak_rss_mib"}
            # Results may differ across implementations. Repetitions of
            # the same input on one binary should give the same pixels.
            assert len({s["rgba_sha256"] for s in samples})==1,(name,lang,"unstable page")
            for sample in samples:
                w,h=sample["pixels"]
                assert sample["transmitted"]>=4*((w*h*4+2)//3)
                assert sample["peak_rss_mib"]>=sample["settled_rss_mib"]
                assert len(bytes.fromhex(sample["rgba_sha256"]))==32
                pixels.add((w,h))
        assert len(pixels)==1,(name,pixels)
        output.append((name,row,next(iter(pixels))))
    return output

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("directory",type=Path,nargs="?",default=Path("target"))
    parser.add_argument("--binaries",action="store_true",help="validate binary hashes and regenerate the reference CSV and DOCX fixtures")
    parser.add_argument("--faster",action="store_true",help="require lower median Rust measurements on every metric")
    opts=parser.parse_args()
    lines,rows,gains=check(opts.directory,opts.binaries)
    print(*lines,sep="\n")
    print(f"\nOpen RSS reduction {min(gains):.1f}% to {max(gains):.1f}%")
    print("First CSV cell p50",pair(rows[-1],"first_p50_ms",3),"ms, p95",pair(rows[-1],"first_p95_ms",3),"ms")
    slower=[(name,key) for name,row in zip(LABELS,rows) for key in row["Rust"]
            if row["Rust"][key]>=row["Haskell"][key]]
    if (opts.directory/"page-bench.json").is_file():
        for name, page, (w,h) in page_results(opts.directory,opts.binaries):
            print(name,f"{w}×{h}",pair(page,"open_ms",2),"ms",pair(page,"open_rss_mib",2),"MiB")
            slower.extend((name,key) for key in page["Rust"] if page["Rust"][key]>=page["Haskell"][key])
    if slower:
        print("Rust matched or exceeded the Haskell measurement for",slower)
        if opts.faster:raise SystemExit(1)
