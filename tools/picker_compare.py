"""Alternate two release builds of examples/picker_bench.rs on Linux."""
import argparse
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[1]


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("before",type=Path)
    parser.add_argument("after",type=Path,nargs="?",default=ROOT/"target/release/examples/picker_bench")
    parser.add_argument("--json",type=Path)
    args=parser.parse_args()
    samples={"before":[],"after":[]}
    hashes=set()
    bins={"before":args.before.resolve(),"after":args.after.resolve()}
    with tempfile.TemporaryDirectory() as d:
        measure=Path(d)/"measure"
        subprocess.run([os.environ.get("CC","cc"),"-O2",ROOT/"tools/decoder_rss.c","-o",measure],check=True)
        for i in range(5):
            for key in list(bins)[::1 if i%2==0 else -1]:
                p=subprocess.run([measure,bins[key]],cwd=d,capture_output=True,text=True,
                                 env={"HOME":d,"XDG_CACHE_HOME":d,"XDG_CONFIG_HOME":d},check=True)
                assert p.stdout.startswith("50000 files,")
                timings=re.findall(r"([0-9.]+) ms",p.stdout)
                assert len(timings)==3
                hashes.add(p.stdout.split()[-1])
                rss=int(re.search(r"peak_rss_kib=(\d+)",p.stderr)[1])/1024
                samples[key].append([*map(float,timings),rss])
    assert len(hashes)==1,hashes
    for key,items in samples.items():
        index,other,narrow,rss=map(statistics.median,zip(*items))
        print(f"{key}: index {index:.3f} ms, other {other:.4f} ms, selective extension {narrow:.4f} ms, "
              f"peak {rss:.2f} MiB, totals {next(iter(hashes))}")
    if args.json:
        args.json.write_text(json.dumps(samples,indent=2)+"\n")


if __name__=="__main__":
    main()
