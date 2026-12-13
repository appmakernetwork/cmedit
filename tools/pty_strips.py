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
        import pty_hints as hints
        import pty_folderview as folder
        for module in (overlay, hints, folder, overlay.ie, overlay.ps):
            module.WORK = root
        hint_home = hints.new_home

        def config_home(*args, **kwargs):
            path = Path(hint_home(*args, **kwargs))
            if (path / ".config/cmedit").is_dir():
                (path / ".config/cmedit-rs").symlink_to("cmedit", target_is_directory=True)
            return str(path)

        hints.new_home = config_home
        for name in sys.argv[1:] or ("dumb_fallback", "view_menu_toggle", "kitty_text", "image_chrome", "document_chrome", "folder_chrome",
                                    "prose_markdown", "prose_lint", "modal_cards", "workspace_graphics"):
            print(f"PTY text overlay {name}", flush=True)
            try:
                getattr(overlay, "scenario_" + name)()
            except Exception:
                if overlay.ie.LAST[0] is not None:
                    print(overlay.ie.LAST[0].screen.text())
                raise
    print("Text overlay tests passed")
