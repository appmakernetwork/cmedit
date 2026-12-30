#!/usr/bin/env python3
"""Make the local comparison and CSV, checking the raw results first."""
import argparse
import csv
import io
import json
from pathlib import Path
import statistics as stats
import sys

from run import HERE, ROOT, check, summarize
from image_open import check_picture, summarize as terminal_summary

DIRECTORY = ROOT/"docs/benchmarks/opening"
NAMES = {"cmedit": "CMeDit", "image": "image", "native": "image native", "zune": "zune-jpeg",
         "jpeg-decoder": "jpeg-decoder", "chafa": "Chafa", "timg": "timg", "before": "Earlier CMeDit"}
LABELS = {
    "small.jpg": "Small JPEG · 400 × 267", "workshop.png": "Workshop PNG · 288 × 144",
    "photo-420.jpg": "JPEG · 1.3 MP · 4:2:0", "photo-444.jpg": "JPEG · 1.3 MP · 4:4:4",
    "photo-prog.jpg": "Progressive JPEG · 1.3 MP", "gray.jpg": "Grayscale JPEG · 1.3 MP",
    "large.jpg": "JPEG · 10.5 MP · 4:2:0", "adwaita.jpg": "JPEG · 16.8 MP · 4:4:4",
    "iss036e036451.jpg": "Aegean Sea · 12 MP · 4:4:4", "iss040e063570.jpg": "Florida at night · 12 MP · 4:4:4",
    "iss059e042046.jpg": "North Atlantic · 20.7 MP · 4:4:4",
    "photo.png": "Painting PNG · 1.3 MP", "screen.png": "Window PNG · 2.1 MP with alpha",
    "large.png": "Painting PNG · 10.5 MP", "photo-lossy.webp": "Lossy WebP · 1.3 MP",
    "photo-lossless.webp": "Lossless WebP · 1.3 MP", "photo.gif": "Still GIF · 1.3 MP",
    "calculator.svg": "SVG · Calculator icon", "gradients.svg": "SVG · gradients",
    "chart.svg": "SVG · rectangle chart", "curves.svg": "SVG · 2,250 curved paths",
}
METRICS = ("ms", "cpu_ms", "peak_mib", "heap_mib", "q1_ms", "q3_ms")
FILES = [f"rust-{mode}-{n}" for mode in ("file", "bytes") for n in (4, 1)]


def load(path):
    return json.loads(path.read_text())


def checked(directory):
    """Match builds, inputs, output pixels and timing summaries across all runs."""
    reports = {stem: load(directory/(stem+".json")) for stem in FILES}
    baseline = reports[FILES[0]]
    for stem, report in reports.items():
        check(report)
        if stem != f"rust-{report['mode']}-{len(report['cpus'])}":
            raise ValueError(f"incorrect CPU count or source in {stem}")
        for attr in ("model", "runs", "binaries", "rustc", "cmedit", "sources", "helpers"):
            if report[attr] != baseline[attr]:
                raise ValueError(f"mismatched {attr} for {stem}")
        for a, b in zip(baseline["cases"], report["cases"], strict=True):
            if a["sha256"] != b["sha256"]:
                raise ValueError("input changed across trials")
            for key, data in a["results"].items():
                actual = b["results"][key]
                if (actual["sha256"], actual["validation"]) != (data["sha256"], data["validation"]):
                    raise ValueError(f"output changed for {key} on {b['file']}")
    terminal = load(directory/"terminal.json")
    if terminal["cpus"] != baseline["cpus"] or terminal["runs"] != baseline["runs"]:
        raise ValueError("terminal settings do not match")
    inputs = {job["file"]:job["sha256"] for job in baseline["cases"]}
    for row in terminal["workloads"]:
        if inputs.setdefault(row["file"], row["sha256"]) != row["sha256"]:
            raise ValueError(f"input changed for {row['file']}")
        check_picture(row)
        for tool in row["tools"].values():
            raw = tool["samples"]
            if len(raw) != terminal["runs"] or terminal_summary(raw) != tool["median"]:
                raise ValueError("terminal samples do not match the summary")
    return reports, terminal


def outcome(a, b, index):
    """Direction of the CMeDit change against a peer on one input."""
    x, y = ([sample[index] for sample in entry["samples"]] for entry in (a, b))
    pairs = list(zip(x, y, strict=True))
    if stats.median(x) <= .9*stats.median(y) and sum(i < j for i, j in pairs)*6 >= len(x)*5:
        return -1
    if stats.median(x) >= 1.1*stats.median(y) and sum(i > j for i, j in pairs)*6 >= len(x)*5:
        return 1
    return 0


def values(item):
    m = item["median"]
    return [item["peak_bytes"]/1048576 if key=="heap_mib" else m[key] for key in METRICS]


def summarize_rows(report):
    """Use a median of per-image medians for each of the 24-scene sets."""
    grouped = {}
    for row in report["cases"]:
        group = row["group"]
        label = group if group.startswith("Kodak") else LABELS[row["file"]]
        if row["scale"] > 1:
            label += f" · 1/{row['scale']}"
        group = "Reduced JPEG" if row["scale"] > 1 else "PNG" if row["file"].endswith(".png") else "JPEG"
        grouped.setdefault((group,label), []).append(row)
    output = []
    for (group, label), cases in grouped.items():
        tools = {}
        for key in cases[0]["results"]:
            measurements = [values(c["results"][key]) for c in cases]
            v = [round(stats.median(seq), 5) for seq in zip(*measurements, strict=True)]
            if len(cases) > 1:
                v[4], _, v[5] = stats.quantiles([m[0] for m in measurements], n=4, method="inclusive")
            tools[key] = v
        output.append(dict(group=group, label=label, n=len(cases), tools=tools))
    return output


def terminal_rows(report):
    result = []
    for case in report["workloads"]:
        values = {}
        for name in ["current", "before", "chafa", "timg"]:
            item = case["tools"][name]
            m = item["median"]
            values["cmedit" if name=="current" else name] = [
                m["open_ms"], None, m["peak_mib"], None, m["q1_ms"], m["q3_ms"]]
        result.append(dict(group=case["mode"], label=LABELS[case["file"]], n=1, tools=values))
    return result


def spreadsheet(reports, terminal):
    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(["mode", "cores", "group", "input", "scale_divisor", "tool", "ms", "q1_ms", "q3_ms",
                     "cpu_ms", "peak_rss_mib", "peak_heap_bytes", "live_heap_bytes", "output_channels",
                     "mean_rgb_error", "max_rgb_error", "terminal_bytes"])
    for report in reports.values():
        for row in report["cases"]:
            for key, item in row["results"].items():
                m, v = item["median"], item["validation"]
                writer.writerow([report["mode"], len(report["cpus"]), row["group"], row["file"],
                                 row["scale"], NAMES[key], m["ms"], m["q1_ms"], m["q3_ms"],
                                 m["cpu_ms"], m["peak_mib"], item["peak_bytes"], item["live_bytes"],
                                 v["channels"], v["rgb_mae"], v["max_error"], None])
    for row in terminal["workloads"]:
        for key, item in row["tools"].items():
            m = item["median"]
            writer.writerow(["terminal", 4, row["mode"], row["file"], None,
                             NAMES["cmedit" if key=="current" else key], m["open_ms"], m["q1_ms"],
                             m["q3_ms"], None, m["peak_mib"], *[None]*5, m["bytes"]])
    return out.getvalue()


def jpeg_cases(report):
    return [r for r in report["cases"] if r["file"].endswith(".jpg") and r["scale"]==1]


def stock_results(directory, reports):
    path = directory/"rust-defaults.json"
    if not path.is_file():
        return {}
    saved = load(path)
    grouped = {}
    if not saved["default_features"]:
        raise ValueError("expected default feature check")
    for n, trial in zip((4, 1), saved["trials"], strict=True):
        ref = reports[f"rust-file-{n}"]
        if trial["runs"]!=ref["runs"] or trial["cpus"]!=ref["cpus"]:
            raise ValueError("default feature run settings changed")
        for case, primary in zip(trial["cases"], jpeg_cases(ref), strict=True):
            if (case["file"],case["sha256"])!=(primary["file"],primary["sha256"]):
                raise ValueError("different default feature input")
            for k in ("cmedit", "image"):
                item = case["results"][k]
                if (item["sha256"]!=primary["results"][k]["sha256"] or
                    len(item["samples"])!=trial["runs"] or item["median"]!=summarize(item["samples"])):
                    raise ValueError("default feature comparison failed")
        grouped[f"stock-file-{n}"] = dict(trial, mode="stock file")
    return grouped


def tally(rows, peer, metric):
    results = [outcome(r["results"]["cmedit"],r["results"][peer],metric) for r in rows]
    return " / ".join(str(results.count(i)) for i in (-1,0,1))


def measured_text(reports, terminal, stock):
    first = next(iter(reports.values()))
    summary = ["# Image opening measurements", "",
        "[Findings](README.md) · [Comparison](comparison.html) · [Method](method.md) · [CSV](medians.csv)", "",
        "## Full JPEGs", "",
        f"Each group covers {len(jpeg_cases(first))} full-resolution decodes. Counts are "
        "**lower / mixed / higher** for CMeDit against the named alternative. A lower or higher "
        f"median requires a change of at least 10% with the same direction in at least five sixths of {first['runs']} "
        "paired rounds. The fastest raw time and the least CPU time can belong to different programs.", "",
        "| Source | Cores | Compared with | Wall time | CPU time | Peak RSS |",
        "| --- | ---: | --- | ---: | ---: | ---: |"]
    for report in list(reports.values())+list(stock.values()):
        cases = jpeg_cases(report)
        for key in cases[0]["results"]:
            if key=="cmedit":
                continue
            measures = " | ".join(tally(cases, key, i) for i in range(3))
            summary.append(f"| {report['mode']} | {len(report['cpus'])} | {NAMES[key]} | {measures} |")
    summary += ["", "**File** includes the warm read from disk cache. **Bytes** starts with the compressed bytes "
        "already in memory. **Stock file** repeats the file comparison with all default features of the image "
        "crate. The main build enables JPEG, PNG and Rayon. The native column keeps the original channels "
        "returned by image, generally RGB. The other decoders produce RGBA. See the CSV for input names, "
        "channel counts, error measurements, time ranges and separately counted heap usage.", ""]
    for report in reports.values():
        mode = "Warm file" if report["mode"]=="file" else "In-memory input"
        n = len(report["cpus"])
        summary += [f"## {mode} · {n} core{'s' if n!=1 else ''}", "",
            "Each entry is **wall ms / total CPU ms / peak RSS MiB**. Kodak rows take the median "
            "of the 24 individual photo medians. Preview fractions apply to both width and height.", "",
            "| Image | CMeDit | image to RGBA | image native | zune-jpeg | jpeg-decoder |",
            "| --- | ---: | ---: | ---: | ---: | ---: |"]
        for row in summarize_rows(report):
            cells = []
            for key in ("cmedit","image","native","zune","jpeg-decoder"):
                v = row["tools"].get(key)
                cells.append(" / ".join(f"{x:.2f}" for x in v[:3]) if v else "—")
            summary.append(f"| {row['label']} | " + " | ".join(cells) + " |")
        summary.append("")
    if stock:
        summary += ["## Default image features", "",
            "Both builds used the same adapter with all default image features enabled. "
            "Values are **wall ms / total CPU ms / peak RSS MiB**. The Kodak rows summarise 24 photos each.", "",
            "| JPEG | CMeDit, 4 cores | image, 4 cores | CMeDit, 1 core | image, 1 core |",
            "| --- | ---: | ---: | ---: | ---: |"]
        columns = [summarize_rows(report) for report in stock.values()]
        for cases in zip(*columns, strict=True):
            values = [" / ".join(f"{v:.2f}" for v in case["tools"][key][:3])
                      for case in cases for key in ("cmedit","image")]
            summary.append(f"| {cases[0]['label']} | " + " | ".join(values) + " |")
        summary.append("")
    for mode, title in [("kitty", "Kitty graphics"), ("cells", "No replies")]:
        summary += [f"## Terminal · {title}", "",
            "Each entry is **launch to first picture in ms / peak RSS MiB**. "
            "Memory covers the process through exit. The driver uses the same 120 × 40 PTY. "
            "Aspect rounding and upscaling differ between viewers.", "",
            "| Input | Previous CMeDit | CMeDit | Chafa | timg |",
            "| --- | ---: | ---: | ---: | ---: |"]
        for r in terminal_rows(terminal):
            if r["group"]==mode:
                cells = [f"{r['tools'][k][0]:.2f} / {r['tools'][k][2]:.2f}" for k in ("before","cmedit","chafa","timg")]
                summary.append(f"| {r['label']} | " + " | ".join(cells) + " |")
        summary.append("")
    summary += ["## Kitty upload dimensions", "",
        "Each entry is **uploaded pixel dimensions / image transfer KiB**. The transfers "
        "include Kitty protocol framing. CMeDit and Chafa send RGBA. The timg transfers contain PNG.", "",
        "| Input | CMeDit | Chafa | timg |", "| --- | ---: | ---: | ---: |"]
    for row in terminal["workloads"]:
        if row["mode"]=="kitty":
            shapes = [row["tools"][k]["first"] for k in ("current","chafa","timg")]
            cells = [f"{x['width']} × {x['height']} / {x['wire_bytes']/1024:,.1f}" for x in shapes]
            summary.append(f"| {LABELS[row['file']]} | " + " | ".join(cells) + " |")
    return "\n".join(summary)+"\n"


def svg_scores(directory):
    with (directory/"svg-external.tsv").open(encoding="utf-8", newline="") as source:
        rows = list(csv.DictReader(source, delimiter="\t"))
    with (directory/"svg-64.tsv").open(encoding="utf-8", newline="") as source:
        small = list(csv.DictReader(source, delimiter="\t"))
    icons = [(r["file"],r["sha256"]) for r in rows if r["set"]=="icons"]
    if not icons or icons != [(r["file"],r["sha256"]) for r in small]:
        raise ValueError("different icon inputs at the two sizes")
    for r in small:
        if r["width"] and int(r["width"])!=64:
            raise ValueError("incorrect icon size")
        r["set"] = "small"
    rows.extend(small)
    panels = {}
    for bg in ["white", "dark"]:
        results = []
        for label, group, unique in [("Icon paths · 256 px", "icons", False), ("Distinct · 256 px", "icons", True),
                                    ("Distinct · 64 px", "small", True),
                                    ("GNOME wallpapers", "wallpapers", True), ("Feature tests", "fixtures", True)]:
            subset = [r for r in rows if r["set"]==group]
            if unique:
                subset = list({r["sha256"]:r for r in subset}.values())
            valid = [r for r in subset if r["width"]]
            passed = lambda row, name: float(row[name+"_"+bg]) <= 1
            counts = [sum(passed(r, k) for r in valid) for k in ["resvg", "librsvg"]]
            counts.append(sum(passed(r,"resvg") and passed(r,"librsvg") for r in valid))
            results.append([label,len(subset),len(valid),*counts])
        percentages = [[r["file"],*[float(r[k+"_"+bg]) for k in ["resvg","librsvg","between"]]]
                       for r in rows if r["set"]=="fixtures"]
        panels[bg]=dict(sets=results, fixtures=percentages)
    return panels


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", nargs="?", type=Path, default=DIRECTORY)
    cli.add_argument("--check", action="store_true")
    args = cli.parse_args()
    reports, terminal = checked(args.directory)
    stock = stock_results(args.directory, reports)
    suites = dict(reports, **stock)
    data = dict(runs=terminal["runs"], names=NAMES, terminal=terminal_rows(terminal),
                results={k:summarize_rows(r) for k,r in suites.items()}, svg=svg_scores(args.directory))
    encoded = json.dumps(data, ensure_ascii=False, separators=(",",":")).replace("<",r"\u003c")
    template = (HERE/"charts.html.in").read_text(encoding="utf-8")
    outputs = {"tables.md":measured_text(reports,terminal,stock), "medians.csv":spreadsheet(suites,terminal),
               "comparison.html":template.replace("__DATA__", encoded)}
    for name, content in outputs.items():
        target=args.directory/name
        if args.check:
            if target.read_text(encoding="utf-8")!=content:
                raise ValueError(f"{name} is out of date")
            print("verified",target)
        else:
            target.write_text(content,encoding="utf-8")
            print("wrote",target)


if __name__=="__main__":
    main()
