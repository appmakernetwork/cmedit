#!/usr/bin/env python3
"""Exercise SVG text and filters inside a 40 MiB editor on a Linux PTY."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"picture_bench"))
from fixtures import HERE, ROOT
from format_bench import environment
import budget
import image_open
import terminal
import visual


def verify(root, editor, checker, reference):
    limited = root/"limited"
    subprocess.run(["cc", "-O2", HERE/"limited.c", "-o", limited], check=True)
    env = environment(root)
    os.environ.clear()
    os.environ.update(env)
    docs = [data for group, _, _, _, data in visual.cases(reference)
            if group in ("pairs", "length", "decoration", "tiles")]
    docs.append((ROOT/"docs/benchmarks/svg/sample.svg").read_bytes())
    if len(docs) != 127:
        raise ValueError("missing SVG controls")
    paths, expected = {}, {}
    for n, doc in enumerate(docs):
        key = f"view-{n}"
        src = paths[key] = root/(key+".svg")
        src.write_bytes(doc)
        full = terminal.viewport(checker, src)
        if not full.getbbox():
            raise ValueError(f"blank reference for {key}")
        expected[key] = hashlib.sha256(full.tobytes()).hexdigest()
        # verify() requires visible half blocks and rejects pixel uploads.
        image_open.sample(editor, [], src, "cells", True, limited)
    print(f"Passed {len(docs)} fresh opens with no terminal replies", flush=True)
    budget.cycles(editor, 40, paths, expected, 1, tuple(paths))
    print(f"Matched all {len(docs)} fitted RGBA frames in one 40 MiB session")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--reference", type=Path, default=Path(os.getenv("REFERENCE", "../cmedit-haskell")))
    cli.add_argument("--editor", type=Path, default=ROOT/"target/release/cmedit")
    cli.add_argument("--svgcheck", type=Path, default=ROOT/"target/release/examples/svgcheck")
    args = cli.parse_args()
    with tempfile.TemporaryDirectory(prefix="view-") as tmp:
        verify(Path(tmp), args.editor.resolve(), args.svgcheck.resolve(), args.reference.resolve())
