"""Run the upstream Kitty row cache, UI and fallback tests."""
from pathlib import Path
import os
import sys
import tempfile

sys.dont_write_bytecode = True
ref = Path(os.environ.get("REFERENCE", "../cmedit")).resolve()
sys.path.insert(0, str(ref / "docs/plans/bench"))
os.environ["CMEDIT_BIN"] = str(Path("cmedit-rs").resolve())
import pty_textoverlay as overlay

if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as root:
        overlay.WORK = root
        for name in sys.argv[1:] or ("dumb_fallback", "view_menu_toggle", "kitty_text", "image_chrome"):
            print(f"PTY text overlay {name}", flush=True)
            try:
                getattr(overlay, "scenario_" + name)()
            except Exception:
                if overlay.ie.LAST[0] is not None:
                    print(overlay.ie.LAST[0].screen.text())
                raise
    print("Text overlay tests passed")
