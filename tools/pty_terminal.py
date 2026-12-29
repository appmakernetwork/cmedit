"""Exercise real child processes in the Rust panel using upstream scenarios."""
import csv
import os
import sys
import tempfile
import time
from pathlib import Path

sys.dont_write_bytecode=True
reference=Path(os.environ.get("REFERENCE","../cmedit")).resolve()
# The upstream PTY inherits the caller's display even with a private
# HOME. Never let it read or replace the desktop clipboard.
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "CMEDIT_SOCKET"):
    os.environ.pop(key, None)
sys.path.insert(0,str(reference/"docs/plans/bench"))
import pty_journal as pj
import pty_term as term
import pty_workflows as workflows

pj.BINARY=str(Path("cmedit-rs").resolve())
make_home=term.new_home

def home():
    path=Path(make_home())
    config=path/".config"
    config.mkdir()
    (config/"cmedit-rs").symlink_to("cmedit",target_is_directory=True)
    return str(path)

start_session=term.session

def mapped_session(home):
    # Allow the restart scenario to create its own permissive cache first.
    cache=Path(home)/".cache"
    if (cache/"cmedit").is_dir():
        (cache/"cmedit").rename(cache/"cmedit-rs")
        (cache/"cmedit").symlink_to("cmedit-rs",target_is_directory=True)
    return start_session(home)

term.session=mapped_session

term.new_home=home

def live_report():
    """Use real, short Bash builtins, including a verified rerun in this test's private HOME."""
    base = Path(couple.new_home())
    s = couple.session(str(base))
    try:
        couple.open_panel(s)
        cmd = "echo ok >> proof"
        for command in ["true", "echo 'one,two'", cmd]:
            couple.run(s, command, settle=0.12)
        proof = base / "proof"
        assert s.until(lambda: proof.exists() and proof.read_text() == "ok\n", 3)
        s.send(term.SHIFT_F9)
        assert s.wait_screen("Recent commands", 5), s.screen.text()
        assert s.wait_screen(cmd, 3)
        s.send(b"\x06")
        assert s.wait_screen("Find:", 3), s.screen.text()
        s.type("#3")
        s.send(b"\r")
        s.pump(1.25)  # cross a refresh with the selection in place
        s.type("c")
        assert s.wait_screen("Copied the command line", 3), s.screen.text()
        s.send(b"\x1b[115;6u")
        assert s.wait_screen("Save a Copy of the Report", 3), s.screen.text()
        s.send(b"\r")
        report = base / "terminal-activity.md"
        assert s.until(report.exists, 3), s.screen.text()
        original = report.read_text()
        assert original.startswith("# Terminal Activity\n") and cmd in original
        assert s.screen.has("[RO]"), s.screen.text()
        s.type("r")
        assert s.until(lambda: proof.read_text()=="ok\nok\n",5), s.screen.text()
        s.send(term.SHIFT_F9)
        assert s.wait_screen("#4 ", 5), s.screen.text()
        assert report.read_text() == original
        s.type("e")
        assert s.wait_screen("terminal-activity.csv", 3), s.screen.text()
        s.send(b"\x1b[115;6u")
        assert s.wait_screen("Save As",3),s.screen.text()
        s.send(b"\r")
        path = base / "terminal-activity.csv"
        assert s.until(path.exists, 3), s.screen.text()
        rows = list(csv.DictReader(path.read_text().splitlines()))
        assert [r["command"] for r in rows] == ["true", "echo 'one,two'", cmd, cmd], rows
        assert all(r["exit"] == "0" for r in rows), rows
        # Once saved, this CSV is a normal named file and may appear in
        # a session snapshot. A new live command must not enter storage.
        private = "echo temp_only_817"
        s.send(term.TOGGLE)
        s.pump(0.25)
        couple.run(s, private, settle=0.25)
        s.send(term.SHIFT_F9)
        assert s.wait_screen("#5 ", 4), s.screen.text()
        s.type("e")
        assert s.wait_screen("terminal-activity.csv", 3), s.screen.text()
        s.type("Z\r")
        s.pump(2.3)
        journal = base / ".cache/cmedit-rs/journal"
        assert not list(journal.glob("*.cmj")) and not list(journal.glob("*.lock"))
        s.send(couple.CTRL_W)
        assert s.wait_screen("Unsaved Changes", 3), s.screen.text()
        s.send(b"\t\r")
        s.pump(0.3)
        couple.quit_editor(s)
        assert private not in path.read_text()
        for root in [base / ".cache/cmedit-rs", base / ".config/cmedit-rs"]:
            for state in root.rglob("*"):
                if state.is_file() and not state.is_symlink():
                    assert private.encode() not in state.read_bytes(), state
    finally:
        s.close()

def teardown():
    # The reference cleanup invokes pkill by name. Check only the PID we own.
    path=Path(home())
    s=term.session(str(path))
    try:
        s.pump(0.3)
        s.send(term.TOGGLE)
        assert s.wait_screen(term.PROMPT.strip(),5)
        s.type("sh -c 'echo $$ > pid; exec sleep 12'\r")
        assert s.wait_screen("●",5),s.screen.text()
        pid=int((path/"pid").read_text())
        proc=Path(f"/proc/{pid}/stat")
        assert proc.exists()
        s.send(term.TOGGLE+term.CTRL_Q)
        assert s.wait_screen("Running Commands",5) and s.screen.has("is running a command")
        s.send(b"\x1b")
        s.pump(.25)
        assert not s.reap() and proc.exists()
        s.send(term.CTRL_Q+b"\r")
        assert s.wait_exit(5)
        deadline=time.monotonic()+3
        while proc.exists() and time.monotonic()<deadline:
            if proc.read_text().split()[2]=="Z": break
            time.sleep(.05)
        assert not proc.exists() or proc.read_text().split()[2]=="Z"
    finally:
        s.close()

if __name__=="__main__":
    cases=dict(term.SCENARIOS)
    cases["teardown"]=teardown
    cases["search"]=workflows.terminal_search
    cases["report"]=live_report
    import pty_term_couple as couple
    for name in ["editor","pipe","socket","flood","marks","forged","rerun","errors"]:
        cases[name]=dict(couple.SCENARIOS)[name]
    with tempfile.TemporaryDirectory() as root:
        term.WORK=couple.WORK=root
        for name in sys.argv[1:] or cases:
            print(f"PTY terminal {name}",flush=True)
            cases[name]()
    print("Terminal tests passed")
