"""Validate a Linux test-original report and summarize original assertion IDs."""

import argparse
import json
import os
from collections import Counter, defaultdict
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parent.parent
PARITY = ROOT / "docs/parity"
TESTS = ROOT / "tests/original"
SUMMARY = PARITY / "results.md"
RESULTS_HEADER = "id\tsource\trust\tstatus\tassertion\tdifference\treason"


def read_rows(path, header):
    """The runner emits literal quotes and escapes tabs in diagnostic values."""
    with path.open(encoding="utf-8") as source:
        if source.readline().rstrip("\n") != header:
            raise ValueError(f"{path}: unexpected header")
        rows = {}
        for line, data in enumerate(source, 2):
            fields = data.rstrip("\n").split("\t")
            if len(fields) != header.count("\t") + 1:
                raise ValueError(f"{path}:{line}: wrong number of fields")
            key = int(fields[0])
            if key in rows:
                raise ValueError(f"{path}:{line}: duplicate ID {key}")
            rows[key] = fields[1:]
        return rows


# A few successful Haskell checks include measurements in their names.
# Match just the variable fields for these IDs in a fresh run. Input
# sizes, thresholds, module names, and the original trace stay exact.
VALUE = r"\d+(?:\.\d+)?(?:e[+-]?\d+)?"
MEASUREMENTS = {
    832: r"\d+(?= ms)",
    1345: rf"(?<=\(){VALUE}(?=s\)$)",
    1452: rf"(?<=\(){VALUE}(?=s\)$)",
    2474: r"\d+(?= MB)",
    2475: r"(?<=live )\d+(?= MB)",
    **dict.fromkeys(range(2476, 2479), r"(?<=ratio )\d+(?=x )"),
    4858: r"(?<=took )\d+(?= ms)",
    5463: r"/cm-\d+-[a-f0-9]+-\d+",
    7345: rf"(?<=in ){VALUE}(?= MiB)",
    7347: r"\d+(?= ms)",
    **dict.fromkeys(range(7377, 7384), rf"{VALUE}(?= MiB\)$)"),
    7385: rf"(?:(?<=allocates )|(?<=x )){VALUE}(?= MiB)",
    7634: r"\d+(?= -> | bytes\)$)",
    7925: r"\d+(?= bytes\)$)",
    **dict.fromkeys((7951, 7954, 7956, 7957, 7959), rf"(?<=\(){VALUE}(?= s\)$)"),
    8141: r"(?<=retained )\d+(?= MB)",
    8142: r"(?<==)\d+(?= MB)",
}


def same_label(i, actual, expected):
    if actual == expected:
        return True
    if i not in MEASUREMENTS:
        return False
    pattern = re.compile(MEASUREMENTS[i])
    return pattern.split(actual) == pattern.split(expected)


def trace_rows(path):
    # Older traces predate call-site collection. Keep their strict check.
    with path.open(encoding="utf-8") as source:
        header = source.readline().rstrip("\n")
    if header == "run_id\tsource\tassertion":
        return {
            i: (src, None, label) for i, (src, label) in read_rows(path, header).items()
        }
    rows = read_rows(path, "run_id\tsource\tline\tassertion")
    for i, (_, lineno, _) in rows.items():
        if not lineno.isdecimal() or int(lineno) == 0:
            raise ValueError(f"#{i} has an invalid Haskell call site")
    return rows


def check_trace(checks, path, fresh):
    original = trace_rows(path)
    if list(original) != list(checks):
        raise ValueError("the supplied Haskell trace has different IDs or ordering")
    for i, (module, _, label) in original.items():
        source, _, expected = checks[i]
        if source != module or not (
            same_label(i, label, expected) if fresh else label == expected
        ):
            raise ValueError(
                f"#{i} differs from the Haskell trace. "
                f"Inventory {source} {expected!r}, reference {module} {label!r}"
            )


def summarize(report, trace=None, fresh_trace=None):
    checks = read_rows(PARITY / "assertions.tsv", "id\tsource\trust\tassertion")
    failures = read_rows(TESTS / "known.tsv", "id\treason\tobserved")
    results = read_rows(report, RESULTS_HEADER)
    if not checks or list(checks) != list(range(1, len(checks) + 1)):
        raise ValueError("the reference inventory has missing or out-of-order IDs")
    if list(results) != list(checks) or failures.keys() - checks.keys():
        raise ValueError(
            "the report must cover the inventory in order, with no unknown exceptions"
        )
    if trace:
        check_trace(checks, trace, False)
    if fresh_trace:
        check_trace(checks, fresh_trace, True)

    counts = defaultdict(Counter)
    lengths = {}
    previous = None
    for i, (source, module, label) in checks.items():
        src, location, status, description, diff, reason = results[i]
        if (src, description) != (source, label):
            raise ValueError(f"#{i} has a different source or label")
        if not re.fullmatch(r"[a-z0-9_]+", module):
            raise ValueError(f"#{i} has no Rust test module")
        name, _, line = location.rpartition(":")
        if name != module + ".rs" or not line.isdecimal():
            raise ValueError(
                f"#{i} is missing its Rust location. Run make test-original on Linux"
            )
        if name not in lengths:
            lengths[name] = len((TESTS / name).read_text(encoding="utf-8").splitlines())
        if not 1 <= int(line) <= lengths[name]:
            raise ValueError(
                f"#{i} has an invalid location {location}. Re-run make test-original"
            )
        if i in failures and (not reason.strip() or not diff.strip()):
            raise ValueError(f"#{i} has no reason or diagnostic")
        expected = "known failure" if i in failures else "pass"
        if status != expected or [reason, diff] != failures.get(i, ["", ""]):
            raise ValueError(f"#{i} differs from the recorded result. Inspect {report}")
        if source in counts and source != previous:
            raise ValueError(f"#{i} is outside the range for {source}")
        counts[source][status] += 1
        previous = source
    return counts


def markdown(counts):
    total = Counter()
    for count in counts.values():
        total.update(count)
    size = sum(total.values())
    passed = total["pass"]
    failed = total["known failure"]
    revision = (PARITY / "reference.txt").read_text().strip()[:7]
    lines = [
        "# Haskell assertions run in Rust",
        "",
        f"Rust ran all **{size:,} assertions** from the Linux suite at CMeDit [`{revision}`](reference.txt).",
        f"**{passed:,} passed ({passed / size:.1%})** and **{failed:,} differed ({failed / size:.1%})**.",
        "",
        "Each row counts calls to the original check function, including generated cases.",
        "One assertion can cover a sequence of events or a whole corpus. The pass rate",
        "measures these checks. Separate Cargo, PTY and rendering tests add no rows here.",
        "A difference can reflect unsupported behaviour, a deliberate choice, fixture",
        "validation or a change in wording. Several assertions can fail for one reason.",
        "",
        "The [inventory](assertions.tsv) maps IDs to Rust modules. The",
        "[failure list](../../tests/original/known.tsv) records the reason and",
        "observed diagnostic for each difference. See the [test notes](../../tests/original/README.md)",
        "for adaptations, runtime requirements and how to add a case.",
        "",
        "## Results by Haskell test module",
        "",
        "Modules with the most differences appear first. Follow an ID range to see the",
        "assertions in Haskell execution order and the Rust files that run them.",
        "",
        "| Haskell module | Original IDs | Run | Passed | Failed | Pass rate |",
        "| --- | ---: | ---: | ---: | ---: | ---: |",
    ]
    start = 1
    ranges = {}
    for name, c in counts.items():
        last = start + sum(c.values()) - 1
        ranges[name] = (start, last)
        start = last + 1
    for name, c in sorted(
        counts.items(), key=lambda item: (-item[1]["known failure"], item[0])
    ):
        n = sum(c.values())
        first, last = ranges[name]
        lines.append(
            f"| `{Path(name).name}` | [{first}–{last}](assertions.tsv#L{first + 1}-L{last + 1}) "
            f"| {n:,} | {c['pass']:,} | {c['known failure']:,} | {c['pass'] / n:.1%} |"
        )
    lines += [
        f"| **All {len(counts)} modules** | 1–{size} | **{size:,}** | **{passed:,}** "
        f"| **{failed:,}** | **{passed / size:.1%}** |",
        "",
        "Regenerate this page from a fresh Linux report in the Rust repository root.",
        "",
        "```sh",
        "make test-original",
        "python3 -B tools/original_summary.py --write",
        "```",
    ]
    return "\n".join(lines) + "\n"


def write_html(report, trace, output):
    """Join validated reports without shipping the two source trees."""
    if not trace:
        raise ValueError(
            "--html needs --fresh-trace with original Haskell line numbers"
        )
    sites = trace_rows(trace)
    entries = []
    for i, (src, location, _, label, diff, reason) in read_rows(
        report, RESULTS_HEADER
    ).items():
        _, line, _ = sites[i]
        if not line:
            raise ValueError("Re-run original_trace.py to record source locations")
        entries.append([i, src, line, location, label, diff, reason])
    data = dict(
        revision=(PARITY / "reference.txt").read_text().strip()[:7],
        rows=entries,
        haskell=os.path.relpath(
            os.environ.get("REFERENCE", ROOT.parent / "cmedit-haskell"), output.parent
        ),
        rust=os.path.relpath(TESTS, output.parent),
    )
    # Original labels contain XML, raw controls and malformed input. Keep
    # them in a non-executable data block and out of HTML attributes.
    encoded = json.dumps(data, separators=(",", ":")).replace("<", r"\u003c")
    template = (
        Path(__file__).with_name("original_report.html").read_text(encoding="utf-8")
    )
    output.write_text(template.replace("__RESULTS__", encoded), encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, default=ROOT / "target/original.tsv")
    parser.add_argument(
        "--trace",
        type=Path,
        help="require an exact match with the original numbered trace",
    )
    parser.add_argument(
        "--fresh-trace",
        type=Path,
        help="compare a new Haskell run, allowing variable measurements in names",
    )
    parser.add_argument("--html", type=Path, help="write the searchable offline report")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--write", action="store_true", help="update docs/parity/results.md"
    )
    mode.add_argument(
        "--check", action="store_true", help="fail if the checked-in summary is stale"
    )
    args = parser.parse_args()
    try:
        text = markdown(summarize(args.report, args.trace, args.fresh_trace))
        if args.write:
            SUMMARY.write_text(text, encoding="utf-8")
        elif args.check:
            if SUMMARY.read_text(encoding="utf-8") != text:
                parser.error("the summary is stale. Re-run with --write")
        else:
            print(text, end="")
        if args.html:
            write_html(args.report, args.fresh_trace, args.html)
            print(args.html)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
