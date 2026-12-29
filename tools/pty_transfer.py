"""Drive the reference Kitty peer in isolated temporary local/remote trees."""
from pathlib import Path
import os
import sys
import tempfile

sys.dont_write_bytecode=True
ref=Path(os.environ.get("REFERENCE","../cmedit")).resolve()
# The upstream PTY inherits the caller's display even with a private
# HOME. Never let it read or replace the desktop clipboard.
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "CMEDIT_SOCKET"):
    os.environ.pop(key, None)
sys.path.insert(0,str(ref/"docs/plans/bench"))
import pty_transfer as transfer

transfer.pj.BINARY=str(Path("cmedit-rs").resolve())
# Some peer cases start several editor sessions with a new home for
# each one. Redirect the configuration at the point each file is written.
terminal_font=transfer.fv.terminal_font
def configure(home):
    terminal_font(home)
    config=Path(home)/".config"/"cmedit-rs"
    if not config.is_symlink():
        config.symlink_to("cmedit",target_is_directory=True)

transfer.fv.terminal_font=configure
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
