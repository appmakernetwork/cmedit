"""Collect the optional upstream image memory scenarios in a single log."""
import argparse
from hashlib import sha256
from pathlib import Path
import os
import re
import subprocess
import sys

FIXTURE = "Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg"


def peak_rows(path, binaries):
    """Load the peak at each scenario end, only for matching binaries."""
    if not path.exists():
        return []
    log = path.read_text()
    if not all(meta["binary_sha256"] in log for meta in binaries.values()):
        return []
    parts = log.split("Haskell reference\n")
    assert len(parts) == 2 and all("Picture tests passed" in p for p in parts)
    rows = []
    for label, pattern in [("Crop + redo", r"  redo"), ("20 heals", r"  after 20 heals"),
                           ("Resize", r"  after 50% resize"),
                           ("Undo", r"  after undo \(resize \+ 5 heals\)")]:
        peaks = [float(re.search(pattern + r": VmHWM ([\d.]+) MiB", p).group(1)) for p in parts]
        rows.append([label, peaks])
    return rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, default=Path("target/image-memory.log"))
    args = parser.parse_args()
    ref = Path(os.environ.get("REFERENCE", "../cmedit-haskell"))
    files = (Path("cmedit"), ref / "cmedit", ref / FIXTURE)
    report = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True)
    for path in files:
        report += f"{sha256(path.read_bytes()).hexdigest()}  {path}\n"
    for option in ([], ["--reference"]):
        if option:
            report += "Haskell reference\n"
        command = [sys.executable, "-u", "tools/pty_picture.py", *option, "cropmem", "retouchmem"]
        with subprocess.Popen(command, stdout=subprocess.PIPE, text=True) as process:
            for line in process.stdout:
                print(line, end="", flush=True)
                report += line
            if process.wait():
                raise SystemExit(process.returncode)
    output = args.output
    output.parent.mkdir(exist_ok=True, parents=True)
    output.write_text(report)


if __name__ == "__main__":
    main()
