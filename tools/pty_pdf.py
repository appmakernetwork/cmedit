"""Real-terminal PDF checks with temporary configuration for each session."""
import os
from pathlib import Path
import sys

sys.dont_write_bytecode = True
ref = Path(os.environ.get("REFERENCE", "../cmedit")).resolve()
sys.path.insert(0, str(ref / "docs/plans/bench"))
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"):
    os.environ.pop(key, None)
import pty_pdf as suite
import pty_pdfstrip as strip

suite.pj.BINARY = str(Path("cmedit-rs").resolve())
original = strip.setup


def setup(*args, **kwargs):
    home, path = original(*args, **kwargs)
    (Path(home) / ".config/cmedit-rs").symlink_to("cmedit", target_is_directory=True)
    return home, path


strip.setup = setup
if __name__ == "__main__":
    if not sys.argv[1:]:
        sys.exit(suite.main())
    if sys.argv[1] == "strip":
        strip.main()
    for name in sys.argv[1:]:
        label = "scenario_" + name
        print(name, flush=True)
        (getattr(suite, label, None) or getattr(strip, label))()
