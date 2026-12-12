"""Drive the reference Kitty peer in isolated temporary local/remote trees."""
from pathlib import Path
import os
import sys
import tempfile

sys.dont_write_bytecode=True
ref=Path(os.environ.get("REFERENCE","../cmedit")).resolve()
sys.path.insert(0,str(ref/"docs/plans/bench"))
import pty_transfer as transfer

transfer.pj.BINARY=str(Path("cmedit-rs").resolve())
create=transfer.new_home

def home():
    path=Path(create())
    cfg=path/".config"
    cfg.mkdir()
    (cfg/"cmedit-rs").symlink_to("cmedit",target_is_directory=True)
    return str(path)

transfer.new_home=home
if __name__=="__main__":
    cases=dict(transfer.SCENARIOS)
    # The combined cancellation test uses a 4 GiB sparse source and sends
    # several gestures before interrupting the copy. Like the reference,
    # stage fixtures on the work volume. A RAM-backed /tmp can publish the
    # entire file before the cancellation key is sent.
    scratch = Path("target").resolve()
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch, prefix="transfer-") as folder:
        transfer.WORK=folder
        for name in sys.argv[1:] or cases:
            print(f"Transfer {name}",flush=True)
            transfer.run(cases[name])
    print("Transfer tests passed")
