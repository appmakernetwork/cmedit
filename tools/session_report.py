#!/usr/bin/env python3
"""Check the saved session benchmark and export the per-input medians."""

import argparse
import csv
import gzip
import json
from pathlib import Path
from statistics import median

from session_bench import BATCHED, CASES, GRIDS, MIX


def require(ok, detail):
    if not ok:
        raise ValueError(detail)


def audit(data):
    labels, n = set(data["editors"]), data["rounds"]
    require({"current", "before"} <= labels and n > 0 and data["repeats"] > 0, "missing controls")
    require(data["units"] == "KiB" and len(data["cpus"]) > 0, "missing units or CPU affinity")
    require(len(set(data["editors"].values())) == len(labels), "duplicate editor")
    require(set(data["files"]) == set(data["inputs"]) == set(CASES), "incomplete inputs")
    cap = data["limit_mib"]
    require(set(data["capped"]) == (set(CASES) if cap else set()), "missing capped launches")
    hashes = {}
    count = 0

    def check(trial, key, limited=False):
        nonlocal count
        require(len(trial["rows"]) == data["repeats"], f"incomplete session on {key}")
        for row in trial["rows"]:
            count += 1
            require(row["frame"] == hashes.setdefault(key, row["frame"]), f"different {key} frames")
            require(row["open_ms"] > 0 and row["close_ms"] > 0, "invalid frame times")
            if CASES.get(key) is None:
                require(row["wire"] and row["wire"] > 0, "missing graphics transfer")
            else:
                require(row["wire"] is None, "unexpected graphics transfer")
            for sample in (trial["initial"], row["opened"], row["closed"]):
                require(0 < sample["anon"] <= sample["rss"] <= sample["virtual"] <= sample["virtual_peak"]
                        and sample["peak"] > 0, "bad memory")
                if limited:
                    require(sample["virtual_peak"] <= cap * 1024, "exceeded address space")

    for name, studies in data["files"].items():
        require(set(studies) == labels, name)
        for trials in studies.values():
            require(len(trials) == n, f"missing trials on {name}")
            for trial in trials:
                require(trial["session_cpu_ms"] > 0, "missing CPU time")
                check(trial, name)
        if cap:
            check(data["capped"][name], name, True)
    for name in ("large.png", "anim.gif"):
        require(hashes["raw/" + name] == hashes[name], f"raw and compressed {name} differ")
    if cap:
        require(set(map(int, data["grids"])) == set(GRIDS), "missing grids")
        for cols, runs in data["grids"].items():
            require(set(map(int, runs)) == {0, cap}, "missing grid controls")
            for limit, session in runs.items():
                check(session, "large.png" if cols == "120" else f"grid-{cols}", bool(int(limit)))
    require(len(data["actions"]) == n, "missing action runs")
    for group in data["actions"]:
        require(set(group) == labels, "missing action controls")
        for label, runs in group.items():
            require(set(runs["switched"]) == set(BATCHED), "missing batched switches")
            for key, session in runs["switched"].items():
                check(session, key)
            for op in ("replace", "replace_all"):
                require(runs[op]["submit_ms"] > 0, "missing replacement timing")
                if label == "current":
                    require(runs[op]["visible"], "replacement did not come into view")
            require(set(runs["typing"]) == {"small.txt", "source.js", "wide.js", "large.txt",
                                             "eight-mib.log", "readings.txt"}, "incomplete edits")
            for case in runs["typing"].values():
                require(0 < case["type_p50_ms"] <= case["type_p95_ms"] <= case["type_p99_ms"],
                        "invalid keystroke timings")
    require(set(data.get("mixed", {})) == (set(MIX) if data["laps"] else set()), "missing mixed runs")
    for mode, runs in data.get("mixed", {}).items():
        require(set(runs) == labels | ({"limited"} if cap else set()), "missing mixed controls")
        for label, trial in runs.items():
            sequence = [row["name"] for row in trial["rows"]]
            require(sequence == MIX[mode] * data["laps"], f"incomplete {mode} lap")
            for row in trial["rows"]:
                count += 1
                require(row["frame"] == hashes[row["name"]], "mixed session frame mismatch")
                require(row["open_ms"] > 0 and row["close_ms"] > 0, "invalid mixed times")
                if label == "limited":
                    require(row["closed"]["virtual_peak"] <= cap * 1024, "mixed address space")
    if "heap" in data:
        heap = data["heap"]
        require(heap["runs"] > 0 and heap["warmups"] > 0, "missing heap trials")
        require(set(heap["files"]) == {Path(k).name for k in CASES}, "missing heap probes")
        for name, values in heap["files"].items():
            require(len(values["shape"]) == len(heap["shape"]), f"invalid document shape for {name}")
            for label in ("before", "current"):
                require(len(values[label]) == heap["runs"], f"incomplete heap probe on {name}")
                for allocated, live, closed in values[label]:
                    require(0 <= live <= allocated and abs(closed) <= allocated,
                            f"invalid heap counts on {name}")
    return count


def summarize(trials):
    frames = [r for t in trials for r in t["rows"]]
    later = [r for t in trials for r in t["rows"][1:]]
    return dict(
        opens=len(frames),
        initial_anon_mib=median(t["initial"]["anon"] for t in trials) / 1024,
        closed_anon_mib=median(t["rows"][-1]["closed"]["anon"] for t in trials) / 1024,
        closed_rss_mib=median(t["rows"][-1]["closed"]["rss"] for t in trials) / 1024,
        peak_rss_mib=median(max(max(row[phase]["peak"], row[phase]["rss"])
                                for row in t["rows"] for phase in ("opened", "closed"))
                            for t in trials) / 1024,
        closed_virtual_mib=median(t["rows"][-1]["closed"]["virtual"] for t in trials) / 1024,
        peak_virtual_mib=median(max(row[phase]["virtual_peak"] for row in t["rows"]
                                    for phase in ("opened", "closed")) for t in trials) / 1024,
        first_ms=median(t["rows"][0]["open_ms"] for t in trials),
        open_ms=median(r["open_ms"] for r in frames),
        reopen_ms=median(r["open_ms"] for r in later) if later else None,
        close_ms=median(r["close_ms"] for r in frames),
        cpu_ms_per_cycle=(median(t["session_cpu_ms"] / len(t["rows"]) for t in trials)
                          if "session_cpu_ms" in trials[0] else None),
        frame_bytes=median(r["wire"] for r in frames) if frames[0]["wire"] else None,
    )


def check_link(path, report, local):
    from format_bench import digest
    from session_ssh import CASES as link_cases, MBPS, RTT, validate

    link = json.loads(gzip.decompress(path.read_bytes()))
    require(link["study"] == digest(report) and link["cpus"] == local["cpus"],
            "the OpenSSH run belongs to a different study")
    require((link["mbps"], link["rtt_ms"]) == (MBPS, RTT) and link["rounds"] > 0,
            "unexpected OpenSSH settings")
    require(set(link["cases"]) == {c[0] for c in link_cases}, "incomplete OpenSSH run")
    count = 0
    for key, cols, cap in link_cases:
        case = link["cases"][key]
        require((case["cols"], case["rows"], case["limit_mib"]) == (cols, cols // 3, cap),
                "unexpected viewport or address space")
        ref = local["grids"][str(cols)]["0"] if cols != 120 else local["files"][key]["current"][0]
        expected = ref["rows"][0]["frame"]
        runs = case["trials"]
        require(set(runs) == {"before", "current"} | ({"limited"} if cap else set()),
                "missing OpenSSH controls")
        for label, rows in runs.items():
            require(len(rows) == link["rounds"], "missing OpenSSH trials")
            for row in rows:
                validate(row, expected, cap if label == "limited" else 0)
                count += 1
        print(key, *(f"{k} {median(r['open_ms'] for r in v):.1f} ms" for k, v in runs.items()))
    print("Verified", count, "OpenSSH trials")


def chart_data(data):
    require({"adaptive", "before", "current"} == set(data["editors"]) and data["repeats"] > 1,
            "the chart needs all three builds and repeated opens")
    metrics = {"Idle anon.": "closed_anon_mib", "Idle RSS": "closed_rss_mib",
               "Peak RSS": "peak_rss_mib", "Peak VM": "peak_virtual_mib",
               "First open": "first_ms", "Reopen": "reopen_ms",
               "CPU": "cpu_ms_per_cycle", "Close": "close_ms"}
    names = {
        "small.txt": "Small text", "eight-mib.log": "8 MiB log", "readings.txt": "Short-line log",
        "large.rs": "11 MiB source", "orders.csv": "432,000-row CSV", "orders.xlsx": "XLSX",
        "orders.ods": "ODS", "totals.xlsx": "XLSX formulas", "tree.zip": "30,000-file ZIP",
        "book.docx": "DOCX", "book.epub": "EPUB", "book.odt": "ODT", "book.rtf": "RTF",
        "multiline.csv": "Multiline CSV", "wide.csv": "10-column CSV", "photo-420.jpg": "JPEG",
        "photo-prog.jpg": "Progressive JPEG", "large.jpg": "Large JPEG", "photo.png": "Photo PNG",
        "screen.png": "Screen PNG", "large.png": "Large PNG", "large.bmp": "Large BMP",
        "indexed.bmp": "Indexed BMP", "large.ppm": "Large PPM", "random.ppm": "Noisy PPM",
        "photo-lossy.webp": "Lossy WebP", "photo-lossless.webp": "Lossless WebP",
        "alpha.webp": "Alpha WebP", "noise.png": "Noise PNG", "photo.gif": "Still GIF",
        "anim.gif": "24-frame GIF", "curves.svg": "SVG", "log.pdf": "PDF",
    }
    labels = ("adaptive", "before", "current")
    rows = {}
    for key, records in data["files"].items():
        protocol, _, leaf = key.rpartition("/")
        suffix = {"": "", "raw": " (raw)", "cells": " (cells)", "sixel": " (Sixel)"}[protocol]
        group = "raw" if protocol else ("files" if CASES[key] else "pixels")
        rows[key] = [names[leaf] + suffix, group]
        for label in labels:
            stats = summarize(records[label])
            rows[key].append([round(stats[m], 4) for m in metrics.values()])

    actions = {
        "Rejected Find¹": ("find_resize", "initial log field rejected closed"),
        "Replace¹": ("replace", "replaced closed"),
        "Replace All¹": ("replace_all", "replaced closed"),
        "New edit after Undo": ("paste", "initial paste undo redo edited"),
        "Shrink terminal": ("find_resize", "small large resized"),
        "Collapse folder": ("browse", "initial expanded collapsed"),
        "Dismiss file picker": ("browse", "initial expanded collapsed picker dismissed"),
    }
    for name, (action, phases) in actions.items():
        rows[name] = [name, "actions"]
        for label in labels:
            samples = [[trial[label][action][p] for p in phases.split()] for trial in data["actions"]]
            anon = median(s[-1]["anon"] for s in samples)
            rss = median(s[-1]["rss"] for s in samples)
            peak = median(max(max(x["rss"], x["peak"]) for x in s) for s in samples)
            virtual = median(max(x["virtual_peak"] for x in s) for s in samples)
            rows[name].append([round(n / 1024, 4) for n in (anon, rss, peak, virtual)])
    for key in BATCHED:
        title = names[key] + " fast close"
        rows[title] = [title, "actions"]
        for label in labels:
            stats = summarize([trial[label]["switched"][key] for trial in data["actions"]])
            rows[title].append([round(stats[m], 4) for m in list(metrics.values())[:4]])
    return dict(rows=rows, metrics=list(metrics), n=data["rounds"], r=data["repeats"],
                cpus=len(data["cpus"]), actions=[k for k, v in rows.items() if v[1] == "actions"])


def check_single(data, single):
    require(len(single["cpus"]) == 1 and len(data["cpus"]) > 1, "expected a single-CPU control")
    for key in ("source", "editors", "inputs", "photo", "scripts", "rounds", "repeats", "laps", "limit_mib"):
        require(data[key] == single[key], f"different single-CPU {key}")
    for name in CASES:
        def picture(d):
            return d["files"][name]["current"][0]["rows"][0]["frame"]
        require(picture(single) == picture(data), f"different single-CPU output for {name}")
    for cols in data.get("grids", {}):
        require(single["grids"][cols]["0"]["rows"][0]["frame"]
                == data["grids"][cols]["0"]["rows"][0]["frame"],
                f"different single-CPU output at {cols} columns")


def lap_history(data):
    if data["laps"] < 2 or not data["limit_mib"]:
        return None
    # Keep the maxima and final samples separate. Averaging a whole lap
    # obscures the high point and loses the last close as a control.
    modes = {}
    for mode, trials in data["mixed"].items():
        size = len(MIX[mode])
        series = {}
        for metric in ("anon", "rss"):
            series[metric] = []
            for label in ("before", "current", "limited"):
                values = [r["closed"][metric] for r in trials[label]["rows"]]
                highs = [max(values[i:i + size]) for i in range(0, len(values), size)]
                series[metric].append([highs, values[size - 1::size]])
        modes[mode] = dict(size=size, series=series)
    return dict(modes=modes, laps=data["laps"], cap=data["limit_mib"], cpus=len(data["cpus"]))


def write_chart(data, path, single=None):
    charts = [chart_data(data)]
    if single:
        charts.append(chart_data(single))
    template = Path(__file__).with_name("session_chart.html.in").read_text()
    inline = json.dumps(charts, separators=(",", ":")).replace("<", "\\u003c")
    lap_data = json.dumps(lap_history(data), separators=(",", ":")).replace("<", "\\u003c")
    path.write_text(template.replace("/*DATA*/", inline).replace("/*LAPS*/", lap_data))


def session_totals(data):
    # A short-lived high point after closing can be hidden by the last sample.
    for mode, runs in data.get("mixed", {}).items():
        for label, trial in runs.items():
            idle = [row["closed"]["anon"] / 1024 for row in trial["rows"]]
            print(f"{mode} {label} after {len(idle)} closes, anonymous MiB "
                  f"highest {max(idle):.2f}, last {idle[-1]:.2f}")
    if "heap" in data:
        balances = [row[2] for file in data["heap"]["files"].values()
                    for label in ("before", "current") for row in file[label]]
        print(f"Net allocated bytes after drop, zero in {balances.count(0)}/{len(balances)}, "
              f"range {min(balances)} to {max(balances)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--csv", type=Path)
    parser.add_argument("--chart", type=Path)
    parser.add_argument("--ssh", type=Path)
    parser.add_argument("--single", type=Path, help="matching one-CPU study for the chart")
    args = parser.parse_args()
    data = json.loads(gzip.decompress(args.report.read_bytes()))
    print("Verified", audit(data), "opens and closes")
    session_totals(data)
    if args.ssh:
        check_link(args.ssh, args.report, data)
    single = None
    if args.single:
        single = json.loads(gzip.decompress(args.single.read_bytes()))
        print("Verified", audit(single), "single-CPU opens and closes")
        check_single(data, single)
        session_totals(single)
    if args.chart:
        write_chart(data, args.chart, single)
    rows = []
    for key, groups in data["files"].items():
        samples = {label: summarize(trials) for label, trials in groups.items()}
        print(f"{key:24}", *(f"{tag} {v['closed_anon_mib']:.2f} MiB" for tag, v in samples.items()))
        rows.extend(dict(input=key, editor=tag, **v) for tag, v in samples.items())
    if args.csv:
        with args.csv.open("w", newline="") as out:
            writer = csv.DictWriter(out, fieldnames=list(rows[0]), lineterminator="\n")
            writer.writeheader()
            for row in rows:
                writer.writerow({k: round(v, 4) if isinstance(v, float) else v for k, v in row.items()})


if __name__ == "__main__":
    main()
