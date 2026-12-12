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

import pty_session as upstream_session
# Import the checkout's pty_session.py ahead of the local PTY helper.
assert Path(upstream_session.__file__).resolve().parent == ref/"docs/plans/bench"

def isolated_home(make):
    def create(*args):
        path=make(*args)
        for name in (".cache",".config"):
            base=Path(path)/name
            base.mkdir(exist_ok=True)
            (base/"cmedit").mkdir(exist_ok=True)
            (base/"cmedit-rs").symlink_to("cmedit",target_is_directory=True)
        return path
    return create

pty_journal.new_home=isolated_home(pty_journal.new_home)
upstream_session.new_home=isolated_home(upstream_session.new_home)

def reload_cases():
    with tempfile.TemporaryDirectory() as home:
        if pty_autoreload.run_main(home):
            return 1
    with tempfile.TemporaryDirectory() as home:
        root = Path(home) / ".config"
        root.mkdir()
        (root / "cmedit-rs").symlink_to("cmedit", target_is_directory=True)
        return pty_autoreload.run_off(home)

tests = {"context": pty_ctxmenu.main, "reload": reload_cases, "journal": pty_journal.main, "session": upstream_session.main}

if __name__ == "__main__":
    for name in sys.argv[1:] or tests:
        if tests[name]():
            sys.exit(1)
