"""Exercise the original malformed and truncated DOCX cases in the Rust reader.
Invalid files may be refused. The two auto-fit workloads must paginate.
Panics and hangs fail.
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

bench = Path(os.getenv("REFERENCE", "../cmedit-haskell")).resolve() / "docs/plans/bench/docx"
tool = Path("target/release/examples/docxcheck").resolve()
target = Path("target/docx").resolve()
target.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(dir=target) as scratch:
    root = Path(scratch)
    clean, hostile, fuzz = (root / name for name in ("clean", "hostile", "fuzz"))
    for script, args in [("gen_docx", [clean]), ("gen_hostile", [hostile]), ("fuzz_docx", [clean, fuzz])]:
        subprocess.run([sys.executable, "-B", bench / f"{script}.py", *args], check=True, stdout=subprocess.DEVNULL)
    with (target / "malformed.tsv").open("w") as log:
        for group in (hostile, fuzz):
            files = sorted(group.glob("*.docx"))
            assert files
            refused = 0
            for doc in files:
                start = time.monotonic()
                result = subprocess.run([tool, root / "trace", doc], text=True, check=True,
                                        env=dict(os.environ, DOCX_VALIDATE_ONLY="1"),
                                        capture_output=True, timeout=20)
                error = "\tERROR\t" in result.stdout
                refused += int(error)
                log.write(f"{time.monotonic()-start:.3f}\t{result.stdout.strip()}\n")
                # These valid stress inputs must reach the last page. A
                # refusal is not sufficient protection against regressions.
                if doc.stem in ("h_autofit_tables", "h_autofit_small_many"):
                    fields = result.stdout.strip().split("\t")
                    if error or int(fields[1]) < 1 or int(fields[4]) > 96 * 1024**2:
                        raise SystemExit(f"Table pagination regression in {doc.name}")
                for f in (root / "trace").glob("*"):
                    f.unlink()
            print(f"{group.name}: {len(files)} inputs finished, {refused} bounded refusals")
