"""Use the original nested terminal scenarios with isolated host resources."""
import os
from pathlib import Path
import sys
import tempfile

sys.dont_write_bytecode = True
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "CMEDIT_SOCKET",
            "DBUS_SESSION_BUS_ADDRESS", "ENV", "BASH_ENV"):
    os.environ.pop(key, None)
ref = Path(os.environ.get("REFERENCE", "../cmedit-haskell")).resolve()
os.environ["CMEDIT_BIN"] = str(Path("cmedit").resolve())
sys.path.insert(0, str(ref / "docs/plans/bench"))
import pty_term_gfx as gfx

if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="cmedit-terminal-") as root:
        gfx.WORK = root
        gfx.main()
