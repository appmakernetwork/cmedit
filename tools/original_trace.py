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


def verify_sources(src):
    hashes = (PARITY / "inventory.tsv").read_text().splitlines()[1:]
    for row in hashes:
        path, _, digest, _ = row.split("\t")
        if sha256((src / path).read_bytes()).hexdigest() != digest:
            raise ValueError(f"Unexpected reference input {path}")


def instrument(src):
    # Pass the location of each invocation through the callback's type.
    # Check can be passed through several layers of helpers. GHC adds
    # the forwarding sites to the front, so the last frame is the call.
    sites = set()
    for path in sorted((src / "test").glob("*Spec.hs")):
        name = path.relative_to(src).as_posix()
        code = path.read_text()
        for line, text in enumerate(code.splitlines(), 1):
            if re.search(r"\bcheck(?:Eq)?\b", text):
                sites.add((name, line))
        if path.name == "Spec.hs":
            code = trace_callback(code)
        code = code.replace(
            "(String -> Bool -> IO ())",
            "(Sites.HasCallStack => String -> Bool -> IO ())",
        )
        offset = code.index("\nimport ") + 1
        lineno = code[:offset].count("\n") + 1
        path.write_text(
            "{-# LANGUAGE RankNTypes #-}\n"
            + code[:offset]
            + "import qualified GHC.Stack as Sites\n"
            + f'{{-# LINE {lineno} "{name}" #-}}\n'
            + code[offset:]
        )
    return sites


def trace_callback(code):
    before = "  let check name cond = do\n        (p, f) <- readIORef results"
    after = r"""  let check :: Sites.HasCallStack => String -> Bool -> IO ()
      check name cond = do
        (p, f) <- readIORef results
        let label = map (\ch -> if ch `elem` ("\t\n\r" :: String) then ' ' else ch) (take 256 name)
            loc = snd (last (Sites.getCallStack Sites.callStack))
        putStrLn ("CMEDIT-CHECK\t" ++ show (p + f + 1) ++ "\t" ++ Sites.srcLocFile loc
                  ++ "\t" ++ show (Sites.srcLocStartLine loc) ++ "\t" ++ label)"""
    eq = "      checkEq name a b = check "
    if code.count(before) != 1 or code.count(eq) != 1:
        raise ValueError("Expected the shared check and checkEq functions")
    start = code.index(eq)
    end = code.index("\n", start)
    # Forward the call site of checkEq, not its definition.
    lineno = code[:end].count("\n") + 2
    wrapper = """      checkEq :: (Sites.HasCallStack, Eq a, Show a) => String -> a -> a -> IO ()
      checkEq name a b = Sites.withFrozenCallStack $ check """
    return (
        code[:start].replace(before, after)
        + wrapper
        + code[start + len(eq) : end]
        + f'\n{{-# LINE {lineno} "test/Spec.hs" #-}}'
        + code[end:]
    )


def run(reference, root, target, jobs, check_inputs=False):
    commit = (PARITY / "reference.txt").read_text().strip()
    if not re.fullmatch("[a-f0-9]{40}", commit):
        raise ValueError("Invalid reference commit")
    src, home, tmp, runtime = (root / name for name in ("src", "home", "tmp", "run"))
    for folder in (src, home, tmp, runtime):
        folder.mkdir(mode=0o700)
    # Use the exact tree even if the adjacent checkout has local edits.
    archive = subprocess.check_output(["git", "-C", reference, "archive", commit])
    subprocess.run(["tar", "-xf", "-", "-C", src], input=archive, check=True)
    verify_sources(src)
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
    if check_inputs:
        # Use the same unmodified archive for the fixture builders and
        # assertion trace, even if the live checkout has unrelated edits.
        subprocess.run(
            ["make", "check-original-inputs", f"REFERENCE={src}"],
            cwd=ROOT,
            env={**env, "CMEDIT_ORIGINAL_BUILD": root / "fixtures"},
            check=True,
        )
    sites = instrument(src)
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
    if result.returncode:
        print(
            "\n".join(
                line for line in result.stdout.splitlines() if not line.startswith(TAG)
            )
        )
        result.check_returncode()
    return numbered(result.stdout, sites)


def numbered(output, sites):
    rows = []
    calls = set()
    for line in output.split("\n"):
        if not line.startswith(TAG):
            if line:
                print(line)
            continue
        number, source, lineno, label = line[len(TAG) :].split("\t")
        if (source, int(lineno)) not in sites:
            raise ValueError(
                f"Invalid call site for assertion #{number} {source}:{lineno}"
            )
        calls.add((source, int(lineno)))
        if int(number) != len(rows) + 1:
            raise ValueError(f"Out-of-order Haskell assertion {number}")
        rows.append("\t".join((number, source, lineno, label.partition(" (got ")[0])))
    if not rows or f"Passed {len(rows)}, failed 0\n" not in output:
        raise ValueError("Incomplete trace or failing reference tests")
    # Also detect a forwarding site accidentally reported as the
    # assertion itself. These two literal labels are conditional on
    # unavailable shared memory or a separately installed math font.
    expected = set()
    for row in (PARITY / "checks.tsv").read_text().splitlines()[1:]:
        source, line, _ = row.split("\t", 2)
        expected.add((source, int(line)))
    optional = {("test/GfxTransportSpec.hs", 550), ("test/TextShapeSpec.hs", 745)}
    missing = expected - calls - optional
    if missing:
        raise ValueError(f"Missing literal assertion sites: {sorted(missing)[:5]}")
    print(
        f"{len(calls):,} distinct call sites, {len(calls & expected):,} in the static index"
    )
    return "run_id\tsource\tline\tassertion\n" + "\n".join(rows) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--reference", type=Path, default=Path(os.environ.get("REFERENCE", "../cmedit-haskell"))
    )
    parser.add_argument(
        "--output", type=Path, default=ROOT / "target/haskell-assertions.tsv"
    )
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument(
        "--check-inputs",
        action="store_true",
        help="also verify the committed fixtures against this exact Git revision",
    )
    parser.add_argument(
        "--unoptimized", action="store_true", help="use the test-full build"
    )
    args = parser.parse_args()
    target = "cmedit-test-o0" if args.unoptimized else "cmedit-test"
    with TemporaryDirectory(prefix="cm-trace-") as root:
        trace = run(
            args.reference.resolve(), Path(root), target, args.jobs, args.check_inputs
        )
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(trace, encoding="utf-8")
    print(args.output)


if __name__ == "__main__":
    main()
