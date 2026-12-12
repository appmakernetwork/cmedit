"""Run unmodified image-editing scenarios against the Rust executable."""
import os
from pathlib import Path
import sys
import tempfile

sys.dont_write_bytecode = True
ref = Path(os.environ.get("REFERENCE", "../cmedit")).resolve()
sys.path.insert(0, str(ref / "docs/plans/bench"))
# Never overwrite the invoking user's desktop clipboard.
for key in ("DISPLAY", "WAYLAND_DISPLAY", "PTY_IMAGEEDIT_KEEP"):
    os.environ.pop(key, None)
reference = sys.argv[1:2] == ["--reference"]
if reference:
    del sys.argv[1]
os.environ["CMEDIT_BIN"] = str(ref / "cmedit" if reference else Path("cmedit-rs").resolve())
import pty_imageedit as ie

cases = {name: fn for name, _, fn in ie.SCENARIOS}
default = [name for name in cases if name not in ie.OPTIONAL]
if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as root:
        ie.WORK = root
        for name in sys.argv[1:] or default:
            print(f"PTY picture {name}", flush=True)
            try:
                cases[name]()
            except Exception:
                if ie.LAST[0] is not None:
                    print(ie.LAST[0].screen.text())
                raise
    print("Picture tests passed")
