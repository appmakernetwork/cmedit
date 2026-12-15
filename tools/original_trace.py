#!/usr/bin/env python3
"""Run the pinned Haskell test suite in a temporary Linux checkout.

Print the module and name in the shared check callback. Never import
results from the Rust harness or derive an assertion from a literal label.
The Rust tests themselves do not depend on any part of this script.
"""

import argparse
from hashlib import sha256
import os
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
PARITY = ROOT / "docs/parity"
TAG = "CMEDIT-CHECK\t"


def instrument(src):
    hashes = (PARITY / "inventory.tsv").read_text().splitlines()[1:]
    for row in hashes:
        path, _, digest, _ = row.split("\t")
        if sha256((src / path).read_bytes()).hexdigest() != digest:
            raise ValueError(f"Unexpected reference input {path}")

    spec = src / "test/Spec.hs"
    code = spec.read_text()
    # Keep checkEq lazy. In particular, do not print an entire document
    # or model via the diagnostic appended to the label on failure.
    before = "  let check name cond = do\n        (p, f) <- readIORef results"
    after = r"""  let check = traceCheck "Spec"
      traceCheck src name cond = do
        (p, f) <- readIORef results
        let label = map (\ch -> if ch `elem` ("\t\n\r" :: String) then ' ' else ch) (take 256 name)
        putStrLn ("CMEDIT-CHECK\t" ++ show (p + f + 1) ++ "\ttest/" ++ src ++ ".hs\t" ++ label)"""
    if code.count(before) != 1:
        raise ValueError("Expected a single shared Haskell check callback")
    code = code.replace(before, after)
    modules = dict(re.findall(r"^import (\w+Spec) \((\w+Spec)\)$", code, re.M))
    for name, entry in modules.items():
        before = f"\n  {entry} check\n"
        if code.count(before) != 1:
            raise ValueError(f"Expected one entry point for {name}")
        code = code.replace(before, f'\n  {entry} (traceCheck "{name}")\n')
    if set(modules) != {path.stem for path in (src / "test").glob("*Spec.hs")} - {
        "Spec"
    }:
        raise ValueError("A test module was not instrumented")
    spec.write_text(code)


def run(reference, root, target, jobs):
    commit = (PARITY / "reference.txt").read_text().strip()
    if not re.fullmatch("[a-f0-9]{40}", commit):
        raise ValueError("Invalid reference commit")
    src, home, tmp, runtime = (root / name for name in ("src", "home", "tmp", "run"))
    for folder in (src, home, tmp, runtime):
        folder.mkdir(mode=0o700)
    # Use the exact tree even if the adjacent checkout has local edits.
    archive = subprocess.check_output(["git", "-C", reference, "archive", commit])
    subprocess.run(["tar", "-xf", "-", "-C", src], input=archive, check=True)
    instrument(src)
    env = dict(
        PATH=os.environ["PATH"],
        HOME=home,
        TMPDIR=tmp,
        SHELL="/bin/bash",
        LANG="C.UTF-8",
        XDG_CONFIG_HOME=home / ".config",
        XDG_CACHE_HOME=home / ".cache",
        XDG_RUNTIME_DIR=runtime,
    )
    dest = env["XDG_CACHE_HOME"] / "cmedit-work/p43/docx"
    dest.mkdir(parents=True)
    bench = Path("docs/plans/bench/docx")
    for name, dirs in [
        ("gen_docx", ["fixtures"]),
        ("gen_hostile", ["hostile"]),
        ("fuzz_docx", ["fixtures", "fuzz"]),
    ]:
        subprocess.run(
            ["python3", "-B", bench / f"{name}.py", *(dest / d for d in dirs)],
            cwd=src,
            env=env,
            check=True,
        )
    subprocess.run(
        ["make", "-s", f"JOBS={jobs}", target, "lint-invariants"],
        cwd=src,
        env=env,
        check=True,
    )
    result = subprocess.run(
        [src / target], cwd=src, env=env, encoding="utf-8", stdout=subprocess.PIPE
    )
    rows = []
    for line in result.stdout.split("\n"):
        if not line.startswith(TAG):
            if line:
                print(line)
            continue
        number, source, label = line[len(TAG) :].split("\t")
        if int(number) != len(rows) + 1:
            raise ValueError(f"Out-of-order Haskell assertion {number}")
        rows.append("\t".join((number, source, label.partition(" (got ")[0])))
    result.check_returncode()
    if not rows or f"Passed {len(rows)}, failed 0\n" not in result.stdout:
        raise ValueError("Incomplete trace or failing reference tests")
    return "run_id\tsource\tassertion\n" + "\n".join(rows) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--reference", type=Path, default=Path(os.environ.get("REFERENCE", "../cmedit"))
    )
    parser.add_argument(
        "--output", type=Path, default=ROOT / "target/haskell-assertions.tsv"
    )
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument(
        "--unoptimized", action="store_true", help="use the test-full build"
    )
    args = parser.parse_args()
    target = "cmedit-test-o0" if args.unoptimized else "cmedit-test"
    with TemporaryDirectory(prefix="cm-trace-") as root:
        trace = run(args.reference.resolve(), Path(root), target, args.jobs)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(trace, encoding="utf-8")
    print(args.output)


if __name__ == "__main__":
    main()
