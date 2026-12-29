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

def validate(item,runs,extra=(),languages=BINS):
    for lang in languages:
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

def previous_results(root, name="previous.json"):
    """Historical comparisons have their own alternating Rust samples."""
    path = root / name
    if not path.is_file():
        return None
    report = json.loads(path.read_text())
    text = json.loads((root / "compare.json").read_text())
    rust = report["binaries"]["Rust"]
    if (report["platform"] != text["platform"] or
            rust["binary_sha256"] != text["binaries"]["Rust"]["binary_sha256"]):
        print("Skipping previous-release results from a different build or host", file=sys.stderr)
        return None
    assert 0 < report["keys_per_run"] <= 90
    assert len(bytes.fromhex(report["binaries"]["Previous"]["binary_sha256"])) == 32
    for filename, body in workloads():
        item = report["workloads"][filename]
        assert item["bytes"] == len(body)
        assert item["fixture_sha256"] == hashlib.sha256(body).hexdigest()
        validate(item,report["runs"],languages=("Rust", "Previous"))
    return report

def previous_table(root, earlier):
    path = root / "table-previous.json"
    if not earlier or not path.is_file():
        return None
    report = json.loads(path.read_text())
    base = json.loads((root / "table-bench.json").read_text())
    if report["platform"] != earlier["platform"] or report["binaries"] != earlier["binaries"]:
        print("Skipping earlier table from a different build or host", file=sys.stderr)
        return None
    for key in ("fixture_sha256", "bytes", "rows", "keys_per_cell"):
        assert report[key] == base[key], key
    validate(report, report["runs"], languages=("Rust", "Previous"))
    return report


def wide_results(root, baseline, other):
    path = root / ("wide-haskell.json" if other == "Haskell" else "wide.json")
    if not path.is_file() or baseline is None:
        return None
    report = json.loads(path.read_text())
    if report["platform"] != baseline["platform"] or report["binaries"] != baseline["binaries"]:
        print("Skipping wide record from a different build or host", file=sys.stderr)
        return None
    from table_bench import make_wide
    with tempfile.TemporaryDirectory() as tmp:
        fixture = Path(tmp) / "wide.csv"
        make_wide(fixture)
        assert fixture.stat().st_size == report["bytes"]
        assert hashlib.sha256(fixture.read_bytes()).hexdigest() == report["fixture_sha256"]
    assert report["rows"] == 3 and report["keys_per_cell"] == 8
    validate(report, report["runs"], languages=("Rust", other))
    return report


def folder_results(root):
    path = root / "folder-bench.json"
    if not path.is_file():
        return None
    report = json.loads(path.read_text())
    text = json.loads((root / "compare.json").read_text())
    if report["platform"] != text["platform"] or any(
            report["binaries"][key] != meta for key, meta in text["binaries"].items()):
        print("Skipping folder results from a different build or host", file=sys.stderr)
        return None
    assert (report["directories"], report["keys"], report["warmup"]) == (100, 60, 6)
    expected = {"open_ms", "key_ms", "p95_ms", "bytes_per_key", "resident_mib",
                "peak_mib", "uploads_per_key", "icon_placements"}
    medians = {}
    for mode in ("cells", "graphics"):
        medians[mode] = {}
        for name, binary in report["binaries"].items():
            assert name in ("Rust", "Haskell", "Previous Rust")
            assert len(bytes.fromhex(binary["binary_sha256"])) == 32
            rows = report["samples"][f"{name} ({mode})"]
            assert len(rows) == report["runs"] > 0
            for row in rows:
                assert set(row) == expected and all(math.isfinite(v) and v >= 0 for v in row.values())
                assert 0 < row["key_ms"] <= row["p95_ms"] and row["open_ms"] > 0
                assert 0 < row["resident_mib"] <= row["peak_mib"] and row["bytes_per_key"] > 0
            medians[mode][name] = {k: statistics.median(row[k] for row in rows) for k in expected}
    return report, medians


def reader_results(root, *, previous=False):
    """Only include timed readers whose regenerated inputs and exports agree."""
    path = root / ("reader-resize.json" if previous else "reader-bench.json")
    if not path.is_file():
        return None
    report = json.loads(path.read_text())
    text = json.loads((root / "compare.json").read_text())
    binaries = report["binaries"]
    assert set(binaries) == ({"Rust", "Previous"} if previous else set(BINS))
    if previous:
        assert len(bytes.fromhex(binaries["Previous"]["binary_sha256"])) == 32
    if report["platform"] != text["platform"] or any(
            meta != text["binaries"][name] for name, meta in binaries.items() if name != "Previous"):
        print(f"Skipping {path.name} from a different build or host", file=sys.stderr)
        return None
    from reader_bench import fixtures
    assert 0 < report["page_keys"] and report["page_keys"] * 37 + 40 < report["paragraphs"] <= 14000
    keys = {"open_ms", "open_mib", "page_p50_ms", "page_p95_ms", "resize_ms", "peak_mib"}
    assert len(report["workloads"]) == 4
    for name, data, exported in fixtures(report["paragraphs"]):
        item = report["workloads"][name]
        assert item["bytes"] == len(data)
        assert item["fixture_sha256"] == hashlib.sha256(data).hexdigest()
        assert item["exported_sha256"] == hashlib.sha256(exported).hexdigest()
        for language in binaries:
            samples = item["samples"][language]
            assert len(samples) == report["runs"] > 0
            assert set(item["medians"][language]) == keys
            for entry in samples:
                assert set(entry) == keys and all(math.isfinite(v) and v > 0 for v in entry.values())
                assert entry["open_mib"] <= entry["peak_mib"]
                assert entry["page_p50_ms"] <= entry["page_p95_ms"]
            for key in keys:
                actual = statistics.median(sample[key] for sample in samples)
                assert round(actual, 4) == item["medians"][language][key], (name, language, key)
    return report


def workbook_results(root):
    """Only combine workbook and PTY measurements of the same executables."""
    path = root / "workbook-bench.json"
    if not path.is_file():
        return None
    report = json.loads(path.read_text())
    text = json.loads((root / "compare.json").read_text())
    binaries = {k: v["binary_sha256"] for k, v in text["binaries"].items()}
    if report["platform"] != text["platform"] or report["binaries"] != binaries:
        print("Skipping workbook results from a different build or host", file=sys.stderr)
        return None
    from workbook_bench import fixture
    count = report["rows"]
    assert 1 <= count <= 12500 and report["formulas"] == count * 4
    with tempfile.TemporaryDirectory(prefix="cmedit-check-sheet-") as tmp:
        expected = fixture(Path(tmp) / "orders.xlsx", count)
    assert len(expected) == report["csv_bytes"]
    assert hashlib.sha256(expected).hexdigest() == report["csv_sha256"]
    medians = {}
    for lang in BINS:
        samples = report["samples"][lang]
        assert len(samples) == report["runs"] > 0
        medians[lang] = {}
        for key in ("elapsed_ms", "peak_mib"):
            values = [s[key] for s in samples]
            assert all(math.isfinite(x) and x > 0 for x in values)
            medians[lang][key] = statistics.median(values)
    return report, medians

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
    readers = reader_results(opts.directory)
    if readers:
        for name, item in readers["workloads"].items():
            row = item["medians"]
            print(name, "open", pair(row, "open_ms", 2), "ms, page p95", pair(row, "page_p95_ms", 3),
                  "ms, resize", pair(row, "resize_ms", 2), "ms, peak", pair(row, "peak_mib", 2), "MiB")
            slower.extend((name, key) for key in row["Rust"] if row["Rust"][key] >= row["Haskell"][key])
    resize = reader_results(opts.directory, previous=True)
    if resize:
        print(f'Checked {resize["runs"]} pairs per reader against the intermediate Rust release')
    result = workbook_results(opts.directory)
    if result:
        sheet, data = result
        print(f'Workbook with {sheet["formulas"]:,} formulas',
              pair(data, "elapsed_ms", 3), "ms", pair(data, "peak_mib", 2), "MiB peak")
        slower.extend(("workbook",key) for key in data["Rust"] if data["Rust"][key]>=data["Haskell"][key])
    previous = previous_results(opts.directory)
    if previous:
        print(f'Checked {previous["runs"]} alternating runs per text file against the earlier Rust release')
        table = previous_table(opts.directory, previous)
        if table:
            print(f'Checked {table["runs"]} CSV pairs against the same earlier Rust release')
        wide = wide_results(opts.directory, previous, "Previous")
        if wide:
            print(f'Checked {wide["runs"]} wide record pairs against the same earlier Rust release')
    wide = wide_results(opts.directory, json.loads((opts.directory / "compare.json").read_text()), "Haskell")
    if wide:
        row = wide["medians"]
        print("Wide cell", "key", pair(row, "edit_p50_ms", 4), "ms, peak", pair(row, "peak_rss_mib", 2), "MiB")
        slower.extend(("wide CSV", key) for key in row["Rust"] if row["Rust"][key] >= row["Haskell"][key])
    folder = folder_results(opts.directory)
    if folder:
        for mode, row in folder[1].items():
            print("Folder", mode, "open", pair(row, "open_ms", 2), "ms, key p95", pair(row, "p95_ms", 3),
                  "ms, peak", pair(row, "peak_mib", 2), "MiB")
            slower.extend(("folder " + mode, key) for key in ("open_ms", "key_ms", "p95_ms", "resident_mib", "peak_mib")
                          if row["Rust"][key] >= row["Haskell"][key])
    cache = previous_results(opts.directory, "syntax-cache.json")
    if cache:
        data = cache["workloads"]["wide.js"]["medians"]
        print("Wide JS typing p50 before and after cache change",
              data["Previous"]["type_p50_ms"], data["Rust"]["type_p50_ms"], "ms")
    if slower:
        print("Rust matched or exceeded the Haskell measurement for",slower)
        if opts.faster:raise SystemExit(1)
