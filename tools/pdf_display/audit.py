"""Check the PDF study's completeness and memory-limit regressions offline."""

import hashlib
import json
from pathlib import Path
from statistics import mean, median
import sys

from report import load


def require(ok, label):
    if not ok:
        raise ValueError(label)


def check_grid(checks, cases, count):
    expected = {f"{key} 120x40" for key in cases} | {
        "noto-serif 80x24",
        "noto-serif 96x30",
    }
    require(checks.keys() == expected, "incomplete 40 MiB grid")
    for name, results in checks.items():
        require(
            len(results["before"]) == 3 and results["current"] == ["match"] * 3,
            f"40 MiB, {count} CPU, {name} {results['current']}",
        )


def check_samples(data, cases, mode, rounds, editors=("before", "current")):
    require(rounds > 0, "empty timing run")
    require(data.keys() == cases.keys(), f"missing {mode} cases")
    tools = set(editors) | ({"poppler"} if mode == "ppm" else set())
    for name, record in data.items():
        require(record.keys() == tools, f"missing {name} build")
        for samples in record.values():
            require(
                len(samples) == rounds and all(min(v) > 0 for v in samples),
                f"incomplete {mode} samples for {name}",
            )


def check_zoom(data, cases):
    require(bool(data), "empty zoom run")
    for key, trial in data.items():
        hashes = trial["current"]
        require(
            len(hashes) == 4
            and "empty" not in hashes
            and hashes[0] == hashes[-1] == cases[key]["frame"][2]
            and trial["capped"] == hashes,
            f"zoom or reset failed on {key}",
        )


def check_cycles(report, cases):
    measured = "sessions" in report
    require(
        report["cycles"] and report["order"] and report["repeats"] > 0,
        "empty close test",
    )
    if measured:
        actual = [(s["pair"], s["limit_mib"], s["editor"]) for s in report["cycles"]]
        expected = [
            (i + 1, cap, build)
            for i in range(report["sessions"])
            for cap in (0, 40)
            for build in report["binaries"]
        ]
        require(sorted(actual) == sorted(expected), "incomplete retention pairs")
    for session in report["cycles"]:
        if measured:
            require(
                session["cpu_ms"] > 0 and session["anonymous_kib"] > 0,
                "missing process data",
            )
        for item, key in zip(
            session["rows"], report["order"] * report["repeats"], strict=True
        ):
            require(
                item["id"] == key and item["rgba"] == cases[key]["frame"][2],
                f"wrong picture after reopening {key}",
            )
            if measured:
                require(
                    item["open_ms"] > 0 and item["anonymous_kib"] > 0,
                    f"missing sample for {key}",
                )
            for state in ("opened", "closed"):
                peak, size, high, rss = item[state]
                require(
                    peak >= size > 0 and high >= rss > 0, f"invalid memory for {key}"
                )
                if session["limit_mib"]:
                    require(
                        peak <= session["limit_mib"] * 1024,
                        f"{state} address space exceeds limit",
                    )


def session_table(report):
    print(
        "Editor / cap MiB / peak RSS / final RSS / final anonymous / open ms / cycle CPU ms"
    )
    for limit in (0, 40):
        for editor in ("before", "allocator", "current"):
            if editor not in report["binaries"]:
                continue
            samples = []
            for run in report["cycles"]:
                if run["editor"] != editor or run["limit_mib"] != limit:
                    continue
                rows = run["rows"]
                snapshots = [
                    row[state] for row in rows for state in ("opened", "closed")
                ]
                samples.append(
                    (
                        max(s[2] for s in snapshots) / 1024,
                        rows[-1]["closed"][3] / 1024,
                        rows[-1]["anonymous_kib"] / 1024,
                        mean(row["open_ms"] for row in rows),
                        run["cpu_ms"] / len(rows),
                    )
                )
            print(
                editor, limit, *(f"{median(c):.2f}" for c in zip(*samples, strict=True))
            )


def audit(root):
    run = json.loads((root / "inputs.json").read_text())
    cases = run["inputs"]
    rounds = run["meta"]["rounds"]
    require(
        rounds > 0 and {"noto-serif", "scan", "inset", "spread"} <= cases.keys(),
        "missing stress cases",
    )
    for key, item in cases.items():
        require(
            item["ppm"]["before"] == item["ppm"]["current"], f"changed raster on {key}"
        )
    for count in (1, 4):
        check_grid(load(root, f"limits-{count}"), cases, count)
        for mode in ("pty", "ppm"):
            check_samples(load(root, f"{mode}-{count}"), cases, mode, rounds)
    check_zoom(load(root, "zoom"), cases)
    extra = load(root, "checks")
    for name in cases:
        for dpi in (72, 144):
            require(f"{name} 1 {dpi}" in extra["pages"], f"missing {name} at {dpi} dpi")
    require(all(v["warning"] == "-" for v in extra["pages"].values()), "page warnings")
    if (root / "ssh.json.gz").exists():
        remote = load(root, "ssh")
        require(
            remote["samples"].keys() == remote["capped"].keys()
            and set(remote["capped"].values()) == {"match"},
            "failed capped SSH frame",
        )
        for k, entry in remote["samples"].items():
            require(
                all(len(entry[b]) == remote["rounds"] for b in ("before", "current")),
                f"missing SSH sample for {k}",
            )
    if (root / "reopen.json.gz").exists():
        check_cycles(load(root, "reopen"), cases)
    if (root / "retention.json.gz").exists():
        after = load(root, "retention")
        editors = set(after["binaries"])
        require(
            after["inputs"]
            == hashlib.sha256((root / "inputs.json").read_bytes()).hexdigest()
            and {"before", "current"} <= editors <= {"before", "allocator", "current"}
            and after["binaries"]["before"] == run["meta"]["binaries"]["current"]
            and after["cpus"] == run["meta"]["cpus"],
            "retention trial used a different baseline",
        )
        for count in ("1", "4"):
            check_grid(after["limits"][count], cases, count)
            for key, results in after["limits"][count].items():
                require(
                    results.keys() == editors
                    and all(v == ["match"] * 3 for v in results.values()),
                    f"failed limited control for {key}",
                )
            check_samples(after["fresh"][count], cases, "pty", after["rounds"], editors)
        check_zoom(after["zoom"], cases)
        for key, results in after["zoom"].items():
            require(
                results.keys() == editors | {"capped"}
                and all(v == results["current"] for v in results.values()),
                f"changed zoom in follow-up on {key}",
            )
        check_cycles(after, cases)
        session_table(after)
        if (root / "stability.json.gz").exists():
            long_run = load(root, "stability")
            count = long_run["copies"] * long_run["passes"] * len(after["order"])
            require(
                long_run["binary"] == after["binaries"]["current"]
                and long_run["inputs"] == after["inputs"]
                and long_run["order"] == after["order"]
                and len(long_run["rows"])
                == len(long_run["instrumented"]["rows"])
                == count
                and count > 0,
                "incomplete long session or mismatched editor",
            )
    print(
        f"{len(cases)} PDFs, {rounds} rounds, all new 40 MiB frames and zoom checks passed"
    )


if __name__ == "__main__":
    audit(Path(sys.argv[1]))
