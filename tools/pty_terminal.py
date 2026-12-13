"""Exercise real child processes in the Rust panel using upstream scenarios."""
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
    import pty_term_couple as couple
    for name in ["editor","pipe","socket","flood","marks","forged","rerun","errors"]:
        cases[name]=dict(couple.SCENARIOS)[name]
    with tempfile.TemporaryDirectory() as root:
        term.WORK=couple.WORK=root
        for name in sys.argv[1:] or cases:
            print(f"PTY terminal {name}",flush=True)
            cases[name]()
    print("Terminal tests passed")
