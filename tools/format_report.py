"""Build the self-contained file-format comparison from checked release samples."""
import argparse
import csv
import io
import json
from pathlib import Path
import statistics

from format_bench import EDITOR, ROOT, check

DEFAULT = ROOT/"docs/benchmarks/formats"
LABELS = {
    "before": "Baseline", "current": "CMeDit", "magick": "ImageMagick", "magick-default": "IM default",
    "7z": "7-Zip", "soffice": "LibreOffice", "ssconvert": "Gnumeric",
    "ffmpeg": "FFmpeg", "mlr": "Miller", "pandoc": "Pandoc", "nano": "GNU nano",
}
PTY_NAMES = {
    "table": "CSV · 32 MiB", "wide": "CSV · 8 MiB quoted cell",
    "small.txt": "Text · 2.6 KiB", "source.js": "JavaScript", "wide.js": "JavaScript · long lines",
    "large.txt": "Text · 1 MiB", "eight-mib.log": "Log · 8 MiB", "readings.txt": "Text · 3.1M short lines",
    "gradients.svg": "SVG · picture", "text.pdf": "PDF · page", "prose_05p_serif.docx": "DOCX · page",
}


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def workload_note(case, key):
    """Describe the input separately from any encoded or scaled output."""
    if key == "reopen":
        old, new = (case["tools"][name]["bytes"]/1024 for name in EDITOR)
        return f"PNG input · {old:,.1f} KiB from the baseline writer · {new:,.1f} KiB from the candidate"
    info = case[key]["current"]["validation"]
    note = f"{case['file']} · {case['bytes']/1024:,.1f} KiB input"
    if "width" in info:
        note += f" · {info['width']} × {info['height']} output pixels"
        if "frames" in info:
            note += f" per frame · {info['frames']} frames"
    elif "cells" in info:
        note += f" · {info['cells']:,} cells in {info['rows']:,} rows"
    elif "words" in info:
        note += f" · {info['words']:,} words"
    elif case["op"] == "unpack":
        note += f" · {case[key]['current']['bytes']/1048576:,.1f} MiB extracted"
    return note


def measurements(report):
    """Leave full commands, hashes, and individual repetitions in the source JSON."""
    check(report)
    rows = []
    for case in report["workloads"]:
        for key in ("tools", "reopen"):
            if key not in case:
                continue
            group = case["category"] if key == "tools" else "Reopen PNG"
            row = dict(id=case["id"], label=case["label"], group=group, tools={})
            row["note"] = workload_note(case, key)
            a, b = (case[key][name] for name in EDITOR)
            row["change"] = [direction(b, a, i) for i in range(3)]
            for name, result in case[key].items():
                m = result["median"]
                row["tools"][name] = [m["wall_ms"], m["cpu_ms"], m["peak_mib"], result["bytes"]/1024,
                                      m["q1_ms"], m["q3_ms"]]
            rows.append(row)
    return rows


def session_stats(case, tool, runs, name):
    summary = case["medians"][tool]
    samples = case["samples"][tool]
    if len(samples) != runs:
        raise ValueError(f"incomplete {name} PTY results")
    for key, value in summary.items():
        if round(statistics.median(s[key] for s in samples), 4) != value:
            raise ValueError(f"incorrect {name} {key} median")
    return summary, samples


def interactive(directory, reference):
    rows = []
    files = {}
    suites = ["table", "wide", "text", "readers", "pages"]
    if (directory/"pty-editors.json").exists():
        suites.append("editors")
    for group in suites:
        report = load(directory/f"pty-{group}.json")
        if (report["cpus"] != reference["cpus"] or report["runs"] != reference["runs"]
                or report["binaries"]["Previous"]["commit"] != reference["baseline"]):
            raise ValueError(f"unmatched PTY settings for {group}")
        for script in ("format_bench.py", "format_fixtures.py"):
            if report["scripts"][script] != reference["scripts"][script]:
                raise ValueError(f"unmatched PTY harness for {script}")
        for build, name in zip(EDITOR, ("Previous", "Rust")):
            expected = reference["builds"][build]
            actual = report["binaries"][name]
            if (actual["binary_sha256"] != expected["cmedit_sha256"]
                    or actual["source_sha256"] != expected["source_sha256"]):
                raise ValueError(f"unmatched PTY executable for {group} {name}")
        for name, case in report.get("workloads", {group: report}).items():
            label = PTY_NAMES.get(name, name.split(".")[-1].upper() + " · reader")
            if group == "text":
                files[name] = case["fixture_sha256"]
            if group == "editors" and files[name] != case["fixture_sha256"]:
                raise ValueError(f"first-edit test used a different input for {name}")
            first_edit = group == "editors"
            row = dict(id=name, label=label, group="First edit" if first_edit else "Editor", tools={}, session={})
            hashes = {}
            tools = {"before": "Previous", "current": "Rust"}
            if first_edit:
                tools.update(Vim="Vim", nano="nano")
            for build, tool in tools.items():
                summary, samples = session_stats(case, tool, report["runs"], name)
                if group == "pages":
                    keys = {(s["rgba_sha256"], tuple(s["pixels"])) for s in samples}
                    if len(keys) != 1:
                        raise ValueError(f"{name} unstable page pixels in {build}")
                    hashes[build] = keys.pop()
                time_key = "edit_ms" if first_edit else "open_ms"
                if first_edit and any(s["text_ms"] > s["edit_ms"] for s in samples):
                    raise ValueError(f"invalid first-edit latency for {name}")
                times = [s[time_key] for s in samples]
                lo, _, hi = statistics.quantiles(times, n=4, method="inclusive")
                peak = summary["peak_mib" if group == "readers" else "peak_rss_mib"]
                row["tools"][build] = [summary[time_key], None, peak, None, lo, hi]
                row["session"][build] = summary
            if group == "pages" and hashes["before"] != hashes["current"]:
                from page_bench import FILES
                import raster_compare
                (old, size), (new, after) = (hashes[k] for k in EDITOR)
                if name not in FILES or size != after:
                    raise ValueError(f"{name} page pixels changed")
                raster_compare.check(case.get("antialias"), size, old, new, scaled=True)
            rows.append(row)
    return rows


def followup(directory, four, one):
    """Keep the extra latency trials separate from the primary measurements."""
    path = directory/"key-latency.json"
    if not path.exists():
        return []
    report = load(path)
    if report["builds"] != four["builds"]:
        raise ValueError("latency follow-up used a different build")
    rows = []
    for reference, trial in zip((four, one), report["trials"], strict=True):
        cpus = trial["cpus"]
        if cpus != reference["cpus"]:
            raise ValueError("mismatched latency CPU settings")
        for suite in ("table", "wide", "text"):
            main = load(directory/f"pty-{suite}.json")
            extra = trial["sessions"][suite]
            runs = extra["runs"]
            if runs != report["runs"] or main["binaries"] != extra["binaries"]:
                raise ValueError(f"mismatched latency settings for {suite}")
            for key, sha in main["scripts"].items():
                if report["scripts"][key] != sha:
                    raise ValueError(f"mismatched latency script {key}")
            for name, original in main.get("workloads", {suite: main}).items():
                case = extra["workloads"][name] if suite == "text" else extra
                if case["fixture_sha256"] != original["fixture_sha256"]:
                    raise ValueError(f"mismatched latency input for {name}")
                previous, current = (session_stats(case, t, runs, name) for t in ("Previous", "Rust"))
                key = {"table": "last_p50_ms", "wide": "move_p50_ms"}.get(suite, "type_p50_ms")
                higher = sum(b[key] > a[key] for a, b in zip(previous[1], current[1], strict=True))
                rows.append((len(cpus), PTY_NAMES[name], previous[0], current[0], key, higher, runs))
    return rows


def heaps(report):
    rows = []
    for name, file in report.get("retention", {}).get("files", {}).items():
        row = dict(id=name, label=name, group="Open heap", tools={})
        for build in EDITOR:
            requested, live, _ = map(statistics.median, zip(*file[build]))
            row["tools"][build] = [live / 1024, requested / 1024]
        rows.append(row)
    return sorted(rows, key=lambda r: -abs(r["tools"]["before"][0] - r["tools"]["current"][0]))


def direction(current, reference, column):
    """Require a 10% median change and agreement in at least five of six rounds."""
    a, b = ([sample[column] for sample in entry["samples"]] for entry in (current, reference))
    x, y = statistics.median(a), statistics.median(b)
    pairs = list(zip(a, b, strict=True))
    if 10*x <= 9*y and 6*sum(i < j for i, j in pairs) >= 5*len(pairs):
        return -1
    if 10*x >= 11*y and 6*sum(i > j for i, j in pairs) >= 5*len(pairs):
        return 1
    return 0


def summary(report):
    categories = {"Baseline": [], "Fastest peer": [], "ImageMagick": []}
    for case in report["workloads"]:
        results = case["tools"]
        categories["Baseline"].append((results["current"], results["before"]))
        peers = [v for k, v in results.items() if k not in EDITOR]
        if peers:
            best = min(peers, key=lambda p: p["median"]["wall_ms"])
            categories["Fastest peer"].append((results["current"], best))
        if "magick" in results:
            categories["ImageMagick"].append((results["current"], results["magick"]))
    counts = {}
    for name, pairs in categories.items():
        if pairs:
            counts[name] = []
            for column in (0, 2):
                signs = [direction(a, b, column) for a, b in pairs]
                counts[name].extend(signs.count(d) for d in (-1, 0, 1))
    return counts


def dataset(directory):
    four = load(directory/"four-cores.json")
    one = load(directory/"one-core.json")
    for key in ("builds", "baseline", "photo_sha256", "tools", "scripts", "cpu", "filesystem",
                "rustc", "python", "pillow", "platform", "adapter_source_sha256"):
        if four[key] != one[key]:
            raise ValueError(f"inconsistent {key} between CPU settings")
    if len(four["cpus"]) != 4 or len(one["cpus"]) != 1:
        raise ValueError("incorrect CPU selection")
    for a, b in zip(four["workloads"], one["workloads"], strict=True):
        if (a["id"], a["sha256"], list(a["tools"])) != (b["id"], b["sha256"], list(b["tools"])):
            raise ValueError(f"inconsistent workload {a['id']}")
        for name in EDITOR:
            if a["tools"][name]["sha256"] != b["tools"][name]["sha256"]:
                raise ValueError(f"CMeDit output changed with CPU count for {a['id']}")
    result = dict(build=four["baseline"][:7], names=LABELS, runs=[four["runs"], one["runs"]],
                  sets=[measurements(four) + interactive(directory, four), measurements(one)],
                  memory=heaps(one), heapRuns=one.get("retention", {}).get("runs", 0),
                  followup=followup(directory, four, one),
                  counts=[summary(four), summary(one)],
                  jpeg={row["label"]: {k: v["validation"]["psnr_db"] for k, v in row["tools"].items()}
                        for row in four["workloads"] if row["op"] == "jpeg"})
    if (directory/"artwork.json").exists():
        extra = load(directory/"artwork.json")
        if any(four[key] != extra[key] for key in ("builds", "baseline", "scripts", "cpu", "cpus", "rustc")):
            raise ValueError("artwork run is from a different build or CPU selection")
        result["artwork"] = dict(runs=extra["runs"], rows=measurements(extra))
    return result


def tables(data):
    result = [
        "# Measurements by task", "",
        "[Release findings](README.md) · [Interactive comparison](comparison.html) · "
        "[CSV of medians](measurements.csv) · [Method](method.md)", "",
        "Each result is **elapsed milliseconds / peak MiB**. Lower values are better. "
        "The ratio divides baseline time by candidate time, so 2× means half the elapsed time. "
        "Each result is a median of fresh processes. Small differences can reflect scheduling "
        "or memory accounting. See the interactive comparison for CPU time and timing ranges.", "",
        "## Repeatability", "",
        "A lower or higher result requires a median at least 10% below or above the reference "
        "and the same direction in at least 5/6 of paired rounds. Other results are mixed. "
        "**Bold time ratios** mark command-line changes that passed both tests against the baseline. "
        "Fastest peer means the external program with the lowest median wall time on that task. "
        "Peak memory uses that same peer. Counts cover the command-line tasks, excluding PNG "
        "reopens and editor sessions. Several tasks share inputs, so these counts describe this corpus. "
        "The ImageMagick row uses compression level 1 on PNG exports.", "",
        "| Cores | Reference | Tasks | Faster | Mixed | Slower | Lower peak | Mixed | Higher peak |",
        "| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for cpus, counts in zip((4, 1), data["counts"]):
        for name, values in counts.items():
            result.append(f"| {cpus} | {name} | {sum(values[:3])} | " + " | ".join(map(str, values)) + " |")
    result.append("")
    for i, rows in enumerate(data["sets"]):
        result.extend([f"## {['Four cores', 'One core'][i]} · {data['runs'][i]} repetitions", ""])
        for group in dict.fromkeys(r["group"] for r in rows):
            result.extend([f"### {group}", ""])
            if group == "Reopen PNG":
                result.extend(["Both columns use the current reader. Only the writer of the PNG changes.", ""])
            if group == "Export":
                result.extend(["For PNG, **ImageMagick** uses compression level 1 and **IM default** uses "
                               "ImageMagick's default compression. Both strip metadata.", ""])
            if group == "Editor":
                result.extend(["Time ends at the usable frame or first complete graphics upload. "
                               "Memory includes the rest of the terminal session under test.", ""])
            if group == "First edit":
                result.extend(["Time ends when the inserted λ first appears in PTY output. "
                               "Peak RSS ends at that edit. Saving and checking every byte follow the measurement.", ""])
            if group == "Tables":
                result.extend(["Only the 24,000-formula comparison requires all answers. The two limit "
                               "tests check the same 50,000 computed and 94,000 unanswered formulas.", ""])
            columns = "| Task | Baseline | Candidate | Ratio |"
            rule = "| --- | ---: | ---: | ---: |"
            peers = group not in ("Reopen PNG", "Editor")
            result.extend([columns + (" Other programs |" if peers else ""), rule + (" --- |" if peers else "")])
            for row in (r for r in rows if r["group"] == group):
                a, b = (row["tools"][k] for k in EDITOR)
                ratio = f"{a[0]/b[0]:.2f}×"
                if "change" in row and row["change"][0]:
                    ratio = f"**{ratio}**"
                line = (f"| {row['label']} | {a[0]:,.2f} / {a[2]:,.2f} | {b[0]:,.2f} / {b[2]:,.2f} | "
                        f"{ratio} |")
                if peers:
                    comparisons = [f"{LABELS.get(k,k)} {v[0]:,.2f} / {v[2]:,.2f}"
                                   for k, v in row["tools"].items() if k not in EDITOR]
                    line += " " + " · ".join(comparisons or ["Editor builds only"]) + " |"
                result.append(line)
            result.append("")
    result.extend(["## Encoded files", "",
                   "Sizes are KiB from the four-core run. PNG size differences preserve the "
                   "decoded pixels between editor builds. The JPEG checks use quality 90 and 4:4:4.", "",
                   "| Export or render | Baseline | Candidate | Other programs |", "| --- | ---: | ---: | --- |"])
    for row in data["sets"][0]:
        if row["group"] in ("Export", "Render"):
            a, b = (row["tools"][k] for k in EDITOR)
            sizes = " · ".join(f"{LABELS.get(k,k)} {v[3]:,.1f}"
                               for k, v in row["tools"].items() if k not in EDITOR)
            result.append(f"| {row['label']} | {a[3]:,.1f} | {b[3]:,.1f} | {sizes} |")
    result.extend(["", "### Decoded JPEG quality", "",
                   "RGB PSNR in dB against the original BMP. Higher values indicate less squared pixel error. "
                   "Both editor builds wrote identical JPEG bytes.", "",
                   "| Image | CMeDit | Other encoders |", "| --- | ---: | --- |"])
    for label, results in data["jpeg"].items():
        others = " · ".join(f"{LABELS.get(k, k)} {v:.2f}" for k, v in results.items() if k not in EDITOR)
        result.append(f"| {label} | {results['current']:.2f} | {others} |")
    result.extend(["", "## Editing and navigation", "",
                   "Times in milliseconds on four cores. Each pair is **baseline / candidate**. "
                   "For key timings, calculate the percentile within each session and take the median "
                   "across sessions. All text and CSV runs check the saved contents.", "",
                   "| Task | Interaction | p50 | p95 | Save |", "| --- | --- | ---: | ---: | ---: |"])
    for row in data["sets"][0]:
        if "session" not in row:
            continue
        a, b = (row["session"][k] for k in EDITOR)
        for label, prefix in [("Typing", "type"), ("Page down", "page"), ("First cell", "first"),
                              ("Last cell", "last"), ("Move", "move"), ("Edit", "edit")]:
            if prefix+"_p50_ms" in a:
                entries = [f"{a[key]:.3f} / {b[key]:.3f}" if key in a else "—"
                           for key in [prefix+"_p50_ms", prefix+"_p95_ms", "save_ms"]]
                result.append(f"| {row['label']} | {label} | " + " | ".join(entries) + " |")
    if data.get("followup"):
        result.extend(["", "### Typing follow-up", "",
                       "These [additional sessions](key-latency.json) use the same inputs and builds. "
                       "Each time is **baseline / candidate** in ms. The key column measures typing in the "
                       "last cell of the large CSV, movement beside the quoted cell, or typing in text. "
                       "The last column counts paired sessions with higher median key latency in the candidate. "
                       "The original comparisons and CSV of medians exclude this follow-up.", "",
                       "| Cores | File | Open | Key p50 | Slower pairs |",
                       "| ---: | --- | ---: | ---: | ---: |"])
        for cores, label, a, b, metric, higher, runs in data["followup"]:
            result.append(f"| {cores} | {label} | {a['open_ms']:.2f} / {b['open_ms']:.2f} | "
                          f"{a[metric]:.4f} / {b[metric]:.4f} | {higher} / {runs} |")
    if data["memory"]:
        result.extend(["", "## Heap usage per document", "",
                       "All values in KiB, measured with a separate single-threaded build after one warm-up. "
                       "Open measures the live Rust allocations at the end of loading. Requested adds up all "
                       "allocation requests during loading, including the new capacity of every reallocation. "
                       "The editor opens the first sheet and prepares the CSV table. It loads SVG source, "
                       "ZIP listings and the normal JPEG preview. Every measured close returned the counter "
                       "to its starting value.", ""])
        example = ["orders.csv", "readings.txt", "log.docx", "multi.ods", "alpha.webp", "photo-0.jxl",
                   "photo-prog.jpg", "screen.png", "tree.zip"]
        memory = {r["id"]: r["tools"] for r in data["memory"]}
        if all(f in memory for f in example):
            old, new = (sum(memory[f][k][0] for f in example) / 1024 for k in EDITOR)
            result.extend([f"Adding the retained bytes for nine documents gives **{old:.1f} MiB** for "
                           f"the baseline and **{new:.1f} MiB** for the candidate. This is a sum of "
                           "individual document allocations, excluding terminal state and later rendering. "
                           "The example uses " + ", ".join(f"`{f}`" for f in example) + ".", ""])
        result.extend(["| Input | Baseline open | Candidate open | Baseline requested | Candidate requested |",
                       "| --- | ---: | ---: | ---: | ---: |"])
        for row in data["memory"]:
            a, b = (row["tools"][k] for k in EDITOR)
            result.append(f"| `{row['label']}` | {a[0]:,.1f} | {b[0]:,.1f} | {a[1]:,.1f} | {b[1]:,.1f} |")
    if "artwork" in data:
        result.extend(["", "## Bundled artwork", "",
                       f"Four cores and {data['artwork']['runs']} runs. These inputs enlarge the repository's "
                       "workshop artwork. Each entry is **elapsed milliseconds / peak MiB**.", "",
                       "| Task | Baseline | Candidate | Other programs |", "| --- | ---: | ---: | --- |"])
        art = data["artwork"]["rows"]
        for row in art:
            if row["group"] == "Reopen PNG":
                continue
            label = row["group"] + " · " + row["label"].replace("painting", "artwork")
            pairs = {k: f"{v[0]:,.2f} / {v[2]:,.2f}" for k, v in row["tools"].items()}
            peers = " · ".join(f"{LABELS.get(k, k)} {v}" for k, v in pairs.items() if k not in EDITOR)
            result.append(f"| {label} | {pairs['before']} | {pairs['current']} | {peers} |")
        result.extend(["", "The same artwork shows how file sizes and reopen times can change with content. "
                       "Sizes are KiB. Both reopen times use the candidate decoder in a fresh process. "
                       "JPEG output is checked for quality and sampling separately from PNG.", "",
                       "| Export | Baseline | Candidate | Other programs | PNG reopen ms, baseline / candidate |",
                       "| --- | ---: | ---: | --- | ---: |"])
        reopens = {r["id"]: r["tools"] for r in art if r["group"] == "Reopen PNG"}
        for row in (r for r in art if r["group"] == "Export"):
            label = row["label"].replace("painting", "artwork")
            a, b = (row["tools"][k] for k in EDITOR)
            sizes = " · ".join(f"{LABELS.get(k,k)} {v[3]:,.1f}"
                               for k, v in row["tools"].items() if k not in EDITOR)
            times = reopens.get(row["id"])
            read = " / ".join(f"{times[k][0]:,.2f}" for k in EDITOR) if times else "—"
            result.append(f"| {label} | {a[3]:,.1f} | {b[3]:,.1f} | {sizes} | {read} |")
    return "\n".join(result) + "\n"


def spreadsheet(data):
    """One line per measured command or open document. Empty cells are unmeasured."""
    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(["suite", "cores", "runs", "operation", "task", "label", "program",
                     "wall_ms", "wall_q1_ms", "wall_q3_ms", "cpu_ms", "peak_rss_mib",
                     "encoded_bytes", "open_heap_bytes", "requested_heap_bytes"])

    def emit(suite, cores, runs, rows):
        for row in rows:
            kind = "terminal" if "session" in row else suite
            label = row["label"].replace("painting", "artwork") if kind == "artwork" else row["label"]
            for name, values in row["tools"].items():
                head = [kind, cores, runs, row["group"], row["id"], label, LABELS.get(name, name)]
                if kind == "heap":
                    live, total = values
                    writer.writerow(head + [None]*6 + [round(live*1024), round(total*1024)])
                else:
                    wall, cpu, peak, kib, low, high = values
                    size = round(kib*1024) if row["group"] in ("Export", "Render") else None
                    writer.writerow(head + [wall, round(low, 4), round(high, 4), cpu, peak, size, None, None])

    for cores, runs, rows in zip((4, 1), data["runs"], data["sets"]):
        emit("main", cores, runs, rows)
    if "artwork" in data:
        emit("artwork", 4, data["artwork"]["runs"], data["artwork"]["rows"])
    if data["memory"]:
        emit("heap", 1, data["heapRuns"], data["memory"])
    return out.getvalue()


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path, nargs="?", default=DEFAULT)
    cli.add_argument("--check", action="store_true", help="verify the saved page matches the measurements")
    args = cli.parse_args()
    report = dataset(args.directory)
    visual = {key: report[key] for key in ("build", "names", "runs", "sets", "memory", "heapRuns")}
    if "artwork" in report:
        visual["artwork"] = report["artwork"]
    data = json.dumps(visual, ensure_ascii=False, separators=(",", ":"))
    html = TEMPLATE.replace("__MEASUREMENTS__", data.replace("<", r"\u003c"))
    for name, text in [("comparison.html", html), ("measurements.md", tables(report)),
                       ("measurements.csv", spreadsheet(report))]:
        dest = args.directory/name
        if args.check:
            if dest.read_text(encoding="utf-8") != text:
                raise ValueError(f"{name} is out of date")
            print(f"Verified {dest}")
        else:
            dest.write_text(text, encoding="utf-8")
            print(f"Wrote {dest}")


TEMPLATE = r'''<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>CMeDit · File format benchmark results</title>
<style>
:root{
  --ink:var(--foreground,#1f2937);--quiet:color-mix(in srgb,var(--ink) 24%,var(--muted-foreground,#556273));
  --line:var(--border,#d6dce2);--ours:var(--chart-2,#087a73);
  --old:var(--muted-foreground,#778499);--other:var(--chart-1,#4c70ba);
  --type:var(--font-sans,system-ui,sans-serif);--code:var(--font-mono,monospace)
}
*{box-sizing:border-box}
body{margin:0;color:var(--ink);font:14px/1.4 var(--type)}
main{max-width:850px;margin-inline:auto}
header,footer,summary,.strip,.readout{display:flex;align-items:center;justify-content:space-between;gap:8px}
header{flex-wrap:wrap;margin-block:8px 4px}
label{font-size:12px;font-weight:550;display:grid;gap:3px;color:var(--quiet);flex:1 0 96px}
select,button{font:inherit;font-size:13px;min-height:34px;border-radius:6px;color:var(--ink);
  border:1px solid var(--line);padding:5px 8px;background:var(--card,#fff)}
select{width:100%}
button:not(:disabled),select:not(:disabled),summary{cursor:pointer}
button:disabled,select:disabled{opacity:.48}
button:hover:not(:disabled){border-color:var(--ours)}
:focus-visible{outline:2px solid var(--ring,var(--ours));outline-offset:2px}
p,small{font-size:12px;color:var(--quiet)}
p{margin:8px 0}
#peerChoice{display:flex;flex:0 0 auto;align-items:center;gap:5px;cursor:pointer}
input{accent-color:var(--ours);margin:0}
[hidden],#peerChoice[hidden]{display:none}
article{border-top:1px solid var(--line);padding:10px 0}
summary{list-style:none;font-size:14px;font-weight:620;line-height:1.3;margin-bottom:6px}
summary::-webkit-details-marker{display:none}
summary span{min-width:0}
summary span::before{display:inline-block;content:'›';font:600 16px var(--type);
  width:14px;color:var(--quiet);transform-origin:32% 56%}
details[open] summary span::before{transform:rotate(90deg)}
summary small{font-variant-numeric:tabular-nums;white-space:nowrap;font-weight:500}
.strip{display:grid;grid-template-columns:105px minmax(24px,1fr) 96px;min-height:20px;gap:10px;
  font-size:12px;font-variant-numeric:tabular-nums;color:var(--quiet)}
.strip.current{color:var(--ink);font-weight:670}
output{text-align:right;font-family:var(--code);font-size:12px}
.track{height:8px;background:color-mix(in srgb,var(--line) 45%,transparent);border-radius:2px}
i{display:block;height:8px;background:var(--other);border-radius:2px}
.current i{background:var(--ours)}
.before i{background:var(--old)}
footer{border-top:1px solid var(--line);padding:9px 0}
#position{font:12px var(--code);color:var(--quiet)}
#notes{margin-top:6px}
footer[hidden]+#notes{margin-top:0;border-top:1px solid var(--line);padding-top:9px}
@media(max-width:510px){
  header{gap:5px}
  label{min-width:0;flex-basis:72px}
  label:first-child{flex-grow:1.45}
  select{font-size:12px;padding-inline:3px}
  .strip{grid-template-columns:82px 1fr 80px;gap:5px;font-size:11px}
  output,summary small{font-size:11px}
  summary{font-size:13px}
}
</style>
</head>
<body>
<main>
<header>
<label>Workload<select id="group"></select></label>
<label>Measure<select id="metric">
<option>Wall time</option><option>CPU time</option><option>Peak RSS</option><option>File size</option>
</select></label>
<label>CPU budget<select id="budget"><option>4 cores</option><option>1 core</option></select></label>
</header>
<div class="readout"><p id="intro"></p>
<label id="peerChoice"><input type="checkbox" id="peers" checked>Show peers</label></div>
<section id="plots" aria-label="Benchmark comparisons"></section>
<footer id="pager"><button id="prev">← Previous</button><span id="position" aria-live="polite"></span>
<button id="next">Next →</button></footer>
<p id="notes"></p>
<noscript>Enable JavaScript to view these local measurements.</noscript>
</main>
<script>
'use strict';
const data=__MEASUREMENTS__;
const el=id=>document.getElementById(id);
const group=el('group'),metric=el('metric'),budget=el('budget'),plots=el('plots');
const picks={'png-large-out':'10.5 MP BMP → PNG','webp-photo-alpha':'Decode WebP with alpha',
  'jxl-tiles':'Decode lossless JPEG XL · 6.8 MP','curves':'Render SVG · 2,250 paths',
  'ods':'Read ODS · 108,000 cells','pdf':'Extract PDF text · 100 pages'};
const groups=['Highlights',...new Set(data.sets[0].map(row=>row.group))];
if(data.memory.length)groups.push('Open heap');
if(data.artwork)groups.push('Artwork');
for(const g of groups)group.add(new Option(g,g));
const notes={
  Highlights:'ImageMagick uses PNG compression level 1. IM default uses its default compression. Open a row for input details and timing ranges. Some specialist decoders emit fewer channels.',
  Decode:'CMeDit writes RGBA. Some other decoders emit RGB or grayscale. JPEG XL uses djxl as the lossy reference. The GIF animation includes all 24 composited frames.',
  Export:'JPEG uses quality 90 and 4:4:4 sampling. For PNG, ImageMagick and pnmtopng use level 1. IM default uses ImageMagick’s default PNG compression. Check file sizes alongside speed.',
  'Reopen PNG':'Both bars use the current reader. Only the PNG writer changes. The source picture is identified by the row label.',
  Render:'Time includes parsing, rendering and PNG encoding. The chart uses integral edges. Antialiasing differs on the curved paths.',
  'Read text':'Plain text must match byte for byte. Documents must preserve all 76,000 words in order. LibreOffice uses a separate fresh user profile per process.',
  Tables:'Gnumeric recalculates formulas. The limit tests cover sheet three of six, where CMeDit reaches its 50,000-formula budget. Only CMeDit builds the editable table.',
  Archives:'The list comparison checks every path and size. CMeDit also draws a directory tree. Extraction writes all member bytes in archive order.',
  Editor:'Linux terminal sessions. Opening ends at the usable screen or the first complete graphics upload. Peak RSS extends through the interaction or 500 ms after upload.',
  'First edit':'Linux PTY with probes ignored. The clock runs from launch through display of the first inserted λ. Each saved file is checked byte for byte after timing.',
  Artwork:'The bundled workshop illustration replaces the painting. File size shows the three exports. Reopening uses the same reader for both PNGs.',
  'Open heap':'Largest changes in retained memory first. A single-threaded counter records opening the first sheet, ZIP directory, SVG source or JPEG preview. Total requests include temporary allocations and reallocations.'
};
const units=['ms','ms','MiB','KiB'];
const pageSize=6;
let page=0;
function number(n){
  return n.toLocaleString('en-US',{minimumFractionDigits:n<10?2:0, maximumFractionDigits:n<10?2:n<100?1:0});
}
function node(tag,parent,text,cls){
  const x=document.createElement(tag);
  if(text!=null)x.textContent=text;
  if(cls)x.className=cls;
  parent.append(x);
  return x;
}
function draw(row,index,count){
  const box=node('article',plots),details=node('details',box),heading=node('summary',details);
  const memory=row.group==='Open heap';
  const now=row.tools.current,old=row.tools.before;
  const pct=100*(now[index]/old[index]-1);
  node('span',heading,row.label);
  node('small',heading,Math.abs(pct)<.5?'Within 0.5%':(pct<0?'−':'+')+Math.abs(pct).toFixed(1)+'% vs baseline');
  const times=Object.entries(row.tools).filter(([k])=>el('peers').checked||k==='current'||k==='before');
  const max=Math.max(...times.map(([,v])=>v[index]));
  const unit=memory?(max>=1024?'MiB':'KiB'):units[index];
  const divisor=memory&&unit==='MiB'?1024:1;
  if(memory){
    node('p',details,'All closes in each build returned the allocation counter to its starting value.');
  }else{
    if(row.note)node('p',details,row.note);
    const range=times.map(([k,v])=>(data.names[k]||k)+' '+number(v[4])+'–'+number(v[5])+' ms');
    node('p',details,'Middle 50% of wall times · '+range.join('   /   '));
    if(row.change && index<3){
      const required=Math.ceil(5*count/6);
      const threshold='a median change of at least 10% and the same direction in at least '+required+' of '+count+' pairs';
      const change=row.change[index],measure=['Wall time','CPU time','Peak RSS'][index];
      node('p',details,measure+(change===0?' is mixed. The test requires ':change<0?' fell, with ':' rose, with ')+threshold+'.');
    }
  }
  for(const [key,v] of times){
    const part=node('div',box,null,'strip '+(key==='current'||key==='before'?key:'peer'));
    node('span',part,data.names[key]||key);
    const rail=node('div',part,null,'track');
    node('i',rail).style.width=(100*v[index]/max)+'%';
    node('output',part,number(v[index]/divisor)+' '+unit);
  }
}
const sizeGroups=['Render','Export','Artwork'];
function render(){
  const g=group.value,terminal=['Editor','First edit'].includes(g),memory=g==='Open heap',art=g==='Artwork';
  if(terminal||art)budget.selectedIndex=0;
  if(memory)budget.selectedIndex=1;
  const i=budget.selectedIndex;
  budget.disabled=terminal||memory||art;
  metric.options[0].text=memory?'Held open':'Wall time';
  metric.options[1].text=memory?'Total requests':'CPU time';
  metric.options[1].disabled=terminal;
  metric.options[2].disabled=memory;
  metric.options[3].disabled=memory||terminal;
  for(const option of metric.options)option.hidden=option.disabled;
  if(!sizeGroups.includes(g)&&metric.selectedIndex===3)metric.selectedIndex=0;
  if(metric.selectedOptions[0].disabled)metric.selectedIndex=0;
  const idx=metric.selectedIndex, rows=data.sets[i];
  const highlights=Object.entries(picks).flatMap(([key,label])=>{
    const row=rows.find(r=>r.id===key&&r.group!=='Reopen PNG');
    return row?[{...row,label}]:[];
  });
  const count=memory?data.heapRuns:art?data.artwork.runs:data.runs[i];
  let choices=rows.filter(r=>r.group===g);
  if(memory)choices=data.memory;
  if(g==='Highlights')choices=highlights.length?highlights:rows.slice(0,pageSize);
  if(art)choices=data.artwork.rows.filter(r=>idx!==3||r.group==='Export').map(r=>({
    ...r,label:(r.group==='Reopen PNG'?'Reopen':r.group)+' · '+r.label.replace('painting','artwork')
  }));
  const start=page*pageSize,end=Math.min(choices.length,start+pageSize);
  el('pager').hidden=choices.length<=pageSize;
  el('peerChoice').hidden=!choices.some(row=>Object.keys(row.tools).length>2);
  el('intro').textContent='Median of '+count+' runs · Lower is better · Each workload has its own scale · Baseline '+data.build;
  plots.replaceChildren();
  for(const row of choices.slice(start,end))draw(row,idx,count);
  el('position').textContent=(start+1)+'–'+end+' of '+choices.length;
  el('prev').disabled=page===0;
  el('next').disabled=end===choices.length;
  el('notes').textContent=notes[g];
}
group.onchange=()=>{page=0;render()};
budget.onchange=render;
el('peers').onchange=render;
metric.onchange=()=>{
  if(group.value==='Artwork')page=0;
  if(metric.selectedIndex===3&&!sizeGroups.includes(group.value)){
    group.value='Export';page=0;
  }
  render();
};
el('prev').onclick=()=>{page--;render()};
el('next').onclick=()=>{page++;render()};
render();
</script>
</body>
</html>
'''


if __name__ == "__main__":
    main()
