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
    with tempfile.TemporaryDirectory() as folder:
        transfer.WORK=folder
        for name in sys.argv[1:] or cases:
            print(f"Transfer {name}",flush=True)
            transfer.run(cases[name])
    print("Transfer tests passed")
