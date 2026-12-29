"""Linux: compare complete XLSX-to-CSV conversion including process startup."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import statistics
import subprocess
import tempfile
import time
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]


def fixture(path, rows):
    data = ['<worksheet><sheetData>']
    expected = []
    running = 0
    for i in range(1, rows + 1):
        count, cents = 1 + i % 12, 51 + (i * 191) % 950
        total = count * cents
        running += total
        label = "large" if total >= 3000 else "small"
        expected.append(f"{i},{count},{cents},{total},{running},{label},{cents}")
        data.append(f'<row r="{i}"><c r="A{i}"><v>{i}</v></c><c r="B{i}"><v>{count}</v></c>'
                    f'<c r="C{i}"><v>{cents}</v></c><c r="D{i}"><f>B{i}*C{i}</f></c>'
                    f'<c r="E{i}"><f>{"E"+str(i-1)+"+" if i>1 else ""}D{i}</f></c>'
                    f'<c r="F{i}"><f>IF(D{i}&gt;=3000,"large","small")</f></c>'
                    f'<c r="G{i}"><f>IFERROR(ROUND(D{i}/B{i},0),0)</f></c></row>')
    data.append("</sheetData></worksheet>")
    with ZipFile(path, "w", ZIP_DEFLATED) as z:
        z.writestr("xl/workbook.xml",'<workbook><sheets><sheet name="Orders" r:id="one"/></sheets></workbook>')
        z.writestr("xl/_rels/workbook.xml.rels",'<Relationships><Relationship Id="one" Target="worksheets/orders.xml"/></Relationships>')
        z.writestr("xl/worksheets/orders.xml","".join(data))
    return "\n".join(expected).encode()


def run(binary, folder, path, expected):
    env = {"HOME": str(folder), "XDG_CONFIG_HOME": str(folder), "XDG_CACHE_HOME": str(folder),
           "XDG_STATE_HOME": str(folder), "LANG": "C.UTF-8", "PATH": os.defpath}
    start = time.perf_counter()
    result = subprocess.run([folder/"measure", binary, "--convert", path], cwd=folder, env=env,
                            stdin=subprocess.DEVNULL, capture_output=True, check=True)
    elapsed = (time.perf_counter() - start) * 1000
    actual = result.stdout
    peak = re.search(rb"peak_rss_kib=([0-9]+)", result.stderr)
    if not peak or actual != expected:
        where = next((i for i, (a, b) in enumerate(zip(actual, expected)) if a != b),
                     min(len(actual), len(expected)))
        raise RuntimeError(f"{binary} failed at byte {where}, expected {expected[where:where+60]!r}, "
                           f"received {actual[where:where+60]!r}, {result.stderr[:1000]!r}")
    return {"elapsed_ms": elapsed, "peak_mib": int(peak[1]) / 1024}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rows", type=int, default=10000)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    if platform.system() != "Linux" or not 1 <= args.rows <= 12500 or args.runs < 1:
        parser.error("requires Linux, 1 to 12,500 rows and a positive run count")
    bins = {"Haskell": Path(os.environ.get("REFERENCE", ROOT.parent/"cmedit-haskell")).resolve()/"cmedit",
            "Rust": ROOT/"cmedit"}
    samples = {name: [] for name in bins}
    with tempfile.TemporaryDirectory(prefix="cmedit-sheet-") as tmp:
        folder = Path(tmp)
        # Running wait4 in the Python process would include the fixture generator.
        subprocess.run([os.environ.get("CC","cc"), "-O2",ROOT/"tools/decoder_rss.c",
                        "-o",folder/"measure"], check=True)
        path = folder/"orders.xlsx"
        expected = fixture(path, args.rows)
        info = {"rows": args.rows, "runs": args.runs, "formulas": args.rows*4, "samples": samples,
                "csv_bytes": len(expected), "csv_sha256": hashlib.sha256(expected).hexdigest(),
                "binaries": {name: hashlib.sha256(p.read_bytes()).hexdigest() for name,p in bins.items()},
                "platform": platform.platform()}
        for i in range(args.runs+1):
            for name in list(bins)[::1 if i%2 else -1]:
                sample = run(bins[name], folder, path, expected)
                if i:
                    samples[name].append(sample)
        print(f"{args.rows:,} orders, {4*args.rows:,} missing answers, {len(expected):,} identical CSV bytes")
        for name, values in samples.items():
            ms = statistics.median(s["elapsed_ms"] for s in values)
            rss = statistics.median(s["peak_mib"] for s in values)
            print(f"{name}: {ms:.3f} ms, {rss:.2f} MiB peak RSS (medians, {args.runs} runs)")
        if args.json:
            args.json.write_text(json.dumps(info, indent=2)+"\n")


if __name__ == "__main__":
    main()
