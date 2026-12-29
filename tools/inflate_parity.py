"""Replay the Haskell DEFLATE stress generator against all three decoders."""
from pathlib import Path
import os
import re
import subprocess
import sys
import tempfile
import zlib

if __name__ == "__main__":
    source = Path(os.environ.get("REFERENCE", "../cmedit-haskell")) / "docs/plans/bench/inflatedyn_fuzz.sh"
    # Reuse only the fixture generator. The rest of the upstream script
    # compares two versions of Haskell and does not invoke the port.
    match = re.search(r"""^python3 - "\$CORPUS" <<[ \t]*'PY'\n(.*?)\nPY$""",
                      source.read_text(), flags=re.MULTILINE | re.DOTALL)
    if not match:
        raise SystemExit(f"DEFLATE generator not found in {source}")
    generator = match.group(1)
    with tempfile.TemporaryDirectory(prefix="cmedit-inflate-") as tmp:
        subprocess.run([sys.executable, "-BI", "-", tmp], input=generator, text=True, check=True)
        corpus = sorted(Path(tmp).iterdir())
        assert len(corpus) >= 38
        for src in corpus:
            data = src.read_bytes()
            raw = src.suffix == ".raw"
            expected = zlib.decompress(data, -15 if raw else 15)
            packed = src.with_suffix(".deflate")
            packed.write_bytes(data if raw else data[2:-4])
            hs = subprocess.check_output(["target/hs-oracle", "inflate", packed], timeout=12)
            assert hs == expected, src.name
            packed.with_suffix(".expected").write_bytes(expected)
        subprocess.run([os.getenv("CARGO", "cargo"), "test", "--release", "--lib",
                        "formats::inflate::parity::reference_streams", "--", "--ignored", "--nocapture"],
                       env=dict(os.environ, CMEDIT_INFLATE_CASES=tmp), check=True)
