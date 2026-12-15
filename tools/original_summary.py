"""Validate a Linux test-original report and summarize original assertion IDs."""
import argparse
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PARITY = ROOT / "docs/parity"
TESTS = ROOT / "tests/original"
SUMMARY = PARITY / "results.md"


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


def summarize(report, trace=None):
    checks = read_rows(PARITY / "assertions.tsv", "id\tsource\trust\tassertion")
    failures = read_rows(TESTS / "known.tsv", "id\treason\tobserved")
    results = read_rows(report, "id\tsource\trust\tstatus\tassertion\tdifference\treason")
    if not checks or list(checks) != list(range(1, len(checks) + 1)):
        raise ValueError("the reference inventory has missing or out-of-order IDs")
    if results.keys() != checks.keys() or failures.keys() - checks.keys():
        raise ValueError("the report and exception list must cover only the current inventory")
    if trace:
        original = read_rows(trace, "run_id\tsource\tassertion")
        if original != {i: [src, label] for i, (src, _, label) in checks.items()}:
            raise ValueError("the inventory differs from the supplied Haskell trace")

    counts = defaultdict(Counter)
    for i, (source, module, label) in checks.items():
        src, location, status, description, diff, reason = results[i]
        if (src, description) != (source, label):
            raise ValueError(f"#{i} has a different source or label")
        if module == "-":
            if location != "-" or i in failures:
                raise ValueError(f"#{i} is not registered")
            expected = "pending"
        else:
            name, _, line = location.rpartition(":")
            if name != module + ".rs" or not line.isdecimal() or not (TESTS / name).is_file():
                raise ValueError(f"#{i} is missing its Rust location. Run make test-original on Linux")
            expected = "known failure" if i in failures else "pass"
        if status != expected or [reason, diff] != failures.get(i, ["", ""]):
            raise ValueError(f"#{i} differs from the recorded result. Inspect {report}")
        counts[source][status] += 1
    return counts


def markdown(counts):
    total = Counter()
    for count in counts.values():
        total.update(count)
    size = sum(total.values())
    ran = size - total["pending"]
    passed = total["pass"]
    failed = total["known failure"]
    revision = (PARITY / "reference.txt").read_text().strip()[:7]
    lines = [
        "# Haskell assertions run in Rust",
        "",
        f"The Linux run covers **{ran:,} of {size:,} assertions ({ran / size:.1%})** "
        f"from CMeDit [`{revision}`](reference.txt).",
        f"Of those run, **{passed:,} passed ({passed / ran:.1%})** and **{failed:,} differed**.",
        f"The passing cases account for {passed / size:.1%} of the complete suite.",
        "",
        "Each row counts calls to the original check function, including generated cases.",
        "A single assertion can check a long sequence of events. Pending cases have no",
        "result. Separate Cargo, PTY, differential and rendering checks add no rows here.",
        "",
        "The [inventory](assertions.tsv) maps IDs to Rust modules. The",
        "[failure list](../../tests/original/known.tsv) records the reason and",
        "observed diagnostic for each difference. See the [test notes](../../tests/original/README.md)",
        "for adaptations, runtime requirements and how to add a case.",
        "",
        "## Results by Haskell test module",
        "",
        "Modules with the most pending assertions appear first.",
        "",
        "| Module | Original | Run | Passed | Failed | Pending |",
        "| --- | ---: | ---: | ---: | ---: | ---: |",
    ]
    for name, c in sorted(counts.items(), key=lambda item: (-item[1]["pending"], item[0])):
        n = sum(c.values())
        lines.append(
            f"| `{Path(name).name}` | {n:,} | {n-c['pending']:,} | {c['pass']:,} "
            f"| {c['known failure']:,} | {c['pending']:,} |"
        )
    lines += [
        f"| **All {len(counts)} modules** | **{size:,}** | **{ran:,}** | **{passed:,}** "
        f"| **{failed:,}** | **{size-ran:,}** |",
        "",
        "Regenerate this page from a fresh Linux report in the Rust repository root.",
        "",
        "```sh",
        "make test-original",
        "python3 -B tools/original_summary.py --write",
        "```",
    ]
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, default=ROOT / "target/original.tsv")
    parser.add_argument("--trace", type=Path, help="also check against the numbered Haskell trace")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="update docs/parity/results.md")
    mode.add_argument("--check", action="store_true", help="fail if the checked-in summary is stale")
    args = parser.parse_args()
    try:
        text = markdown(summarize(args.report, args.trace))
        if args.write:
            SUMMARY.write_text(text, encoding="utf-8")
        elif args.check:
            if SUMMARY.read_text(encoding="utf-8") != text:
                parser.error("the summary is stale. Re-run with --write")
        else:
            print(text, end="")
    except (OSError, ValueError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
