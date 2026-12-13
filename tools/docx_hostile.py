"""Exercise the original malformed and truncated DOCX cases in the Rust reader.
A refusal or an incomplete rendering is acceptable. Panics and hangs fail.
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

bench = Path(os.getenv("REFERENCE", "../cmedit")).resolve() / "docs/plans/bench/docx"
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
                result = subprocess.run([tool, root / "trace", doc], text=True, check=True, capture_output=True, timeout=20)
                refused += int("\tERROR\t" in result.stdout)
                log.write(f"{time.monotonic()-start:.3f}\t{result.stdout.strip()}\n")
                for f in (root / "trace").glob("*.tsv"):
                    f.unlink()
            print(f"{group.name}: {len(files)} inputs finished, {refused} bounded refusals")
