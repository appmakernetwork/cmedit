"""Run upstream PTY assertions directly with the Rust executable.

Only the binary and disposable XDG paths are adapted. Leave the reference
checkout, the user's settings, and the upstream assertions untouched.
"""
import os
from pathlib import Path
import sys
import tempfile

sys.dont_write_bytecode = True
ref = Path(os.environ.get("REFERENCE", "../cmedit")).resolve()
sys.path.insert(0, str(ref / "docs/plans/bench"))
import pty_journal
import pty_autoreload
import pty_ctxmenu

pty_journal.BINARY = str(Path("cmedit-rs").resolve())

def reload_cases():
    with tempfile.TemporaryDirectory() as home:
        if pty_autoreload.run_main(home):
            return 1
    with tempfile.TemporaryDirectory() as home:
        root = Path(home) / ".config"
        root.mkdir()
        (root / "cmedit-rs").symlink_to("cmedit", target_is_directory=True)
        return pty_autoreload.run_off(home)

tests = {"context": pty_ctxmenu.main, "reload": reload_cases}

if __name__ == "__main__":
    for name in sys.argv[1:] or tests:
        if tests[name]():
            sys.exit(1)
