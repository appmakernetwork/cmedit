"""Rebuild the CSV and standalone comparison from the individual samples."""

import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys


def load(root, name):
    return json.loads(gzip.decompress((root / f"{name}.json.gz").read_bytes()))


def describe(before, current):
    a, b = median(before), median(current)
    lower = sum(y < x for x, y in zip(before, current, strict=True))
    higher = sum(y > x for x, y in zip(before, current, strict=True))
    change = (1 - b / a) * 100
    if change >= 10 and lower * 6 >= len(before) * 5:
        evidence = "lower"
    elif change <= -10 and higher * 6 >= len(before) * 5:
        evidence = "higher"
    else:
        evidence = "mixed"
    return dict(
        before=round(a, 4),
        current=round(b, 4),
        reduction_pct=round(change, 3),
        lower_pairs=lower,
        rounds=len(before),
        evidence=evidence,
    )


def main(root):
    inputs = json.loads((root / "inputs.json").read_text())["inputs"]
    columns = ["time", "cpu", "rss", "bytes"]
    charts = {}
    rows = []
    for count in (1, 4):
        for mode in ["pty", "ppm"] + (
            ["ssh"] if count == 4 and (root / "ssh.json.gz").is_file() else []
        ):
            name = f"{mode}-{count}"
            data = load(root, name) if mode != "ssh" else load(root, mode)["samples"]
            for base in ["before", "poppler"] if mode == "ppm" else ["before"]:
                group = charts.setdefault(
                    name if base == "before" else f"poppler-{count}", {}
                )
                for key, record in data.items():
                    case = group.setdefault(key, {})
                    for j, metric in enumerate(columns[: len(record[base][0])]):
                        stats = describe(
                            [s[j] for s in record[base]],
                            [s[j] for s in record["current"]],
                        )
                        case[metric] = [
                            stats[k] for k in ("before", "current", "reduction_pct")
                        ]
                        rows.append(
                            dict(
                                mode=mode,
                                cpus=count,
                                reference=base,
                                case=key,
                                category=inputs[key]["category"],
                                metric=metric,
                                **stats,
                            )
                        )
        limits = load(root, f"limits-{count}")
        for build in ("before", "current"):
            attempts = [
                v
                for key, checks in limits.items()
                if key.endswith("120x40")
                for v in checks[build]
            ]
            print(
                count,
                "CPU",
                build,
                "40 MiB",
                attempts.count("match"),
                "/",
                len(attempts),
            )
    with (root / "medians.csv").open("w") as f:
        writer = csv.DictWriter(f, fieldnames=rows[0].keys(), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    summary = {}
    for name, cases in charts.items():
        for kind, include in {
            "all": lambda c: True,
            "ordinary": lambda c: c not in ("scan", "large-system-font"),
            "scan": lambda c: c == "scan",
            "large-font": lambda c: c == "large-system-font",
            "installed": lambda c: c == "installed",
        }.items():
            subset = [
                case for key, case in cases.items() if include(inputs[key]["category"])
            ]
            if not subset:
                continue
            row = {"files": len(subset)}
            for metric in ("time", "cpu", "rss"):
                row[metric] = [
                    round(median(x[metric][i] for x in subset), 3) for i in range(3)
                ]
            summary.setdefault(name, {})[kind] = row
    (root / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    differences = {
        k: [round(v["comparison"].get("different_pct", -1), 3), bool(v["notes"])]
        for k, v in inputs.items()
    }
    page = Path(__file__).with_name("chart.html.in").read_text()
    data = dict(charts=charts, differences=differences, summary=summary)
    inline = json.dumps(data, separators=(",", ":")).replace("<", "\\u003c")
    (root / "comparison.html").write_text(page.replace("/*DATA*/", inline))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
