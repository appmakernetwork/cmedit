"""Check that closing a large RGB scan releases its anonymous pages on glibc."""

import argparse
import os
from pathlib import Path
import platform
import runpy
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent / "picture_bench"))
from budget import cycles
from format_bench import environment


def check(editor):
    if sys.platform != "linux" or platform.libc_ver()[0] != "glibc":
        print("Skipping the Linux glibc close test")
        return
    ref = Path(os.getenv("REFERENCE", "../cmedit-haskell"))
    page_doc = runpy.run_path(str(ref / "docs/plans/bench/gen_pdfrender.py"))[
        "page_doc"
    ]
    w, h = 2400, 1800
    row = b"\x21\x50\x70" * (w // 2) + b"\xf0\xb0\x50" * (w // 2)
    attrs = (
        f"/Type /XObject /Subtype /Image /Width {w} /Height {h} "
        "/ColorSpace /DeviceRGB /BitsPerComponent 8"
    )
    with tempfile.TemporaryDirectory() as home:
        root = Path(home)
        env = environment(root)
        os.environ.clear()
        os.environ.update(env)
        path = root / "rgb.pdf"
        page_doc(
            "q 432 0 0 324 0 0 cm /I Do Q",
            "/XObject << /I 5 0 R >>",
            media="[0 0 432 324]",
            extra_objs=[(5, (attrs, row * h))],
        ).write(path)
        # Freeing the first scan can raise glibc's thresholds for the next.
        result = cycles(editor, 0, {"rgb": path}, None, 3, ("rgb",), profile=True)
    if len({frame["rgba"] for frame in result["rows"]}) != 1:
        raise ValueError("changed scan on reopening")
    start = result["anonymous_kib"]
    closed = [frame["anonymous_kib"] for frame in result["rows"]]
    print(f"Anonymous KiB before {start}, after closes {closed}")
    # Leave room for caches and allocator metadata. Half a scan is excessive.
    if (max(closed) - start) * 1024 >= w * h * 3 // 2:
        raise ValueError("retained scan pages after closing the PDF")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--editor", type=Path, default=Path("cmedit"))
    check(cli.parse_args().editor.resolve())
