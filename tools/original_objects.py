#!/usr/bin/env python3
"""Capture the actual chart and drawing inputs of the Haskell tests.

Only regeneration needs the other checkout and GHC. Build instrumented copies
under target and check each original predicate, including dynamic XML builders.
Documents already captured in corpus.zip.zlib are not generated twice.
"""

import argparse
from pathlib import Path
import re
import subprocess
import zipfile

from original_docx import DEST, compile_source, pack

# Record XML at entry to the real parser, with a delimiter after each
# assertion has evaluated its inputs. Keep actual bytes, never pass/fail
# results. Haskell can share a previously parsed chart across checks.
MAIN = r"""
captureInput :: Text -> Text
captureInput xml = trace ('\x1c' : T.unpack xml ++ "\x1f") xml

main = ENTRY $ \name ok ->
  if ok then traceIO ('\x1d' : name ++ "\x1f") else error name
"""


def capture(ref, spec_name, start, stop):
    spec = (ref / "test" / f"{spec_name}.hs").read_text()
    source = re.sub(
        r"^module .* where",
        "module Main where\nimport Debug.Trace (trace, traceIO)",
        spec,
        count=1,
        flags=re.M,
    )
    if source.count("case parseTreeText xml of") != 1:
        raise ValueError(f"Unexpected XML entry point in {spec_name}")
    source = source.replace(
        "case parseTreeText xml of", "case parseTreeText (captureInput xml) of"
    )
    source = source.replace("\n  fixtureCorpusTests check\n", "\n")
    if spec_name == "DocxDrawSpec":
        before = '  check "preset: all requested presets are defined"'
        source = source.replace(
            before,
            """  putStrLn (T.unpack (T.unwords requiredPresets))
  putStrLn (T.unpack (T.unwords presetNames))
"""
            + before,
        )
    source += MAIN.replace("ENTRY", spec_name[0].lower() + spec_name[1:])
    exe = compile_source(ref, source)
    run = subprocess.run([exe], capture_output=True)
    if run.returncode:
        raise RuntimeError(run.stderr[-500:].decode())
    inventory = Path("docs/parity/assertions.tsv").read_text().splitlines()
    records = {}
    if spec_name == "DocxDrawSpec":
        requested, names = run.stdout.splitlines()
        if len(names.split()) != 130:
            raise ValueError("Unexpected preset count")
        records.update({"required.txt": requested, "presets.txt": names})
    index, part = start, 0
    for kind, data in re.findall(b"([\x1c\x1d])([^\x1f]*)\x1f", run.stderr):
        if kind == b"\x1c":
            records[f"{index}.{part}.xml"] = data
            part += 1
        else:
            if data.decode() != inventory[index].split("\t", 3)[-1]:
                raise ValueError(f"Unexpected check #{index} {data[:90]}")
            index, part = index + 1, 0
    if index != stop or part or not records:
        raise ValueError(f"Missing cases at {index}")
    return records


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, default=Path("../cmedit-haskell"))
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    records = capture(args.reference, "DocxChartSpec", 10192, 10240)
    records.update(capture(args.reference, "DocxDrawSpec", 10129, 10192))
    data = pack(records, zipfile.ZIP_DEFLATED)
    path = DEST / "objects.zip"
    if args.check:
        if path.read_bytes() != data:
            raise SystemExit(f"{path} differs from reference inputs")
    else:
        path.write_bytes(data)
    print(f"{path}  {len(records)} inputs, {len(data)} bytes")
