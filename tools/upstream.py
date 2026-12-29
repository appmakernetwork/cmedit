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
# The upstream PTY inherits the caller's display even with a private
# HOME. Never let it read or replace the desktop clipboard.
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "CMEDIT_SOCKET"):
    os.environ.pop(key, None)
sys.path.insert(0, str(ref / "docs/plans/bench"))
import pty_journal
import pty_autoreload
import pty_ctxmenu

pty_journal.BINARY = str(Path("cmedit-rs").resolve())

import pty_session as upstream_session
import pty_workspace
import pty_pdf
import pty_workflows as workflows
# Import the checkout's pty_session.py ahead of the local PTY helper.
assert Path(upstream_session.__file__).resolve().parent == ref/"docs/plans/bench"

def isolated_home(make):
    def create(*args):
        path=make(*args)
        for name in (".cache",".config"):
            base=Path(path)/name
            base.mkdir(exist_ok=True)
            # Point the reference test's lookup *at* the new program's
            # directory. The editor is free to create it, or leave it absent.
            if name==".config": (base/"cmedit-rs").mkdir(exist_ok=True)
            (base/"cmedit").symlink_to("cmedit-rs",target_is_directory=True)
        return path
    return create

pty_workspace.new_home=isolated_home(pty_workspace.new_home)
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

def batch():
    workflows.run(workflows.bulk, {"a.csv": b"name,age\nBen,23\n",
                  **{f"item{i}.txt": b"item%d\n" % i for i in range(2,10)}})
    workflows.run(workflows.save_race, {"one.txt":b"bravo\n", "two.txt":b"second\n"})
    workflows.run(workflows.save_bench,
                  {f"item{i}.txt":b"item%d\n"%i+b"body0123456789!\n"*65536 for i in range(1,9)})

def search_cases():
    workflows.run(workflows.tables, {"a.csv": b"name,age\nBen,23\n", "b.txt": b"bravo\n"})
    workflows.run(workflows.replace, {"a.txt": b"cat cats\n","b.txt": b"cats dogs\n","c.txt": b"cat dog\n"})

def reader_cases():
    workflows.run(workflows.readers,{"a.csv":b"x,y\n1,2\n","book.pdf":pty_pdf.make_pdf(4),"note.txt":b"body\n"})
    workflows.reader_restart()
    workflows.other_readers()
    pty_pdf.scenario_portable()
    pty_pdf.scenario_no_exec()

def graphics():
    import pty_hints
    with tempfile.TemporaryDirectory() as scratch:
        pty_hints.WORK=scratch
        pty_hints.scenario_kitty()
        pty_hints.scenario_sixel()
        pty_hints.scenario_click()
        pty_hints.scenario_dragown()
    print("passed Kitty and sixel image mode changes")

tests = {"graphics":graphics, "readers":reader_cases, "pager":workflows.paged_restart, "search":search_cases, "batch":batch, "context": pty_ctxmenu.main, "reload": reload_cases, "journal": pty_journal.main, "session": upstream_session.main, "workspace": pty_workspace.main}

if __name__ == "__main__":
    for name in sys.argv[1:] or tests:
        if tests[name]():
            sys.exit(1)
