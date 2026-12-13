"""Run the upstream Kitty row cache, UI and fallback tests."""
from pathlib import Path
import os
import sys
import tempfile

sys.dont_write_bytecode = True
ref = Path(os.environ.get("REFERENCE", "../cmedit")).resolve()
# The upstream PTY inherits the caller's display even with a private
# HOME. Never let it read or replace the desktop clipboard.
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "CMEDIT_SOCKET"):
    os.environ.pop(key, None)
sys.path.insert(0, str(ref / "docs/plans/bench"))
os.environ["CMEDIT_BIN"] = str(Path("cmedit-rs").resolve())
import pty_textoverlay as overlay

def folder_roundtrip():
    """Check pixel fences and placement ownership using current ID ranges.

    pty_folderview.full_graphics predates graphical bars in the folder
    view. The upstream text overlay tests now require those bars.
    """
    from pty_folderview import make_folder, places, UNPLACE, FIRST_ID, has
    ie = overlay.ie
    check = overlay.check
    text = (overlay.TEXT_FIRST_ID, overlay.TEXT_LAST_ID)
    bars = (overlay.CHROME_FIRST_ID, overlay.CHROME_LAST_ID)
    with tempfile.TemporaryDirectory(dir=overlay.WORK) as home:
        path = make_folder(home)
        session = ie.session(home, ["--text-render=kitty", path],
                             ie.KITTY_REPLY, decrqm="track")
        try:
            check(session.until(lambda: places(session) and has(session, "Search"), 15),
                  "Folder grid did not open")
            ie.wait_quiet(session)
            check(session.px_answers and b"\x1b[?1016h" not in session.raw,
                  "Folder switched to pixel coordinates")
            check(overlay.places_in(session, *bars), "Missing graphical bars")
            check(not overlay.places_in(session, *text), "Text covered the grid")
            tiles = {int(m.group(2)) for m in places(session)
                     if int(m.group(1)) >= FIRST_ID}
            mark = len(session.raw)
            session.type("no")
            overlay.key(session, b"\r")
            check(session.until(lambda: overlay.places_in(session, *text, mark)
                                and ie.pixel_live(session), 10),
                  "Text view did not place rows and enable pixel coordinates")
            removed = {int(m.group(2)) for m in UNPLACE.finditer(session.raw, mark)
                       if int(m.group(1)) >= FIRST_ID}
            check(tiles and tiles <= removed, "Folder placement survived opening a file")
            mark = len(session.raw)
            overlay.key(session, b"\x1b,")
            check(session.until(lambda: places(session, mark)
                                and session.px_answers[-1] == 2, 10),
                  "Returning to the grid did not restore cell coordinates")
            ie.wait_quiet(session)
            tail = session.raw[mark:]
            check(b"\x1b[?1016l" in tail and b"\x1b[?1016$p" in tail.split(b"\x1b[?1016l", 1)[1],
                  "Missing pixel-mode reset fence")
            check(not overlay.places_in(session, *text, mark),
                  "Text strips placed over the restored grid")
            check(any(text[0] <= int(m.group(1)) < text[1]
                      for m in UNPLACE.finditer(session.raw, mark))
                  or overlay.deletes_in(session, *text, mark), "Stale text placements")
        finally:
            session.close()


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
        for name in sys.argv[1:] or ("dumb_fallback", "view_menu_toggle", "kitty_text", "image_chrome", "document_chrome", "folder_chrome", "folder_roundtrip",
                                    "prose_markdown", "prose_lint", "modal_cards", "workspace_graphics",
                                    "stripsix","stripkitty"):
            print(f"PTY text overlay {name}", flush=True)
            try:
                if name == "folder_roundtrip":
                    folder_roundtrip()
                elif name in ("stripsix","stripkitty"):
                    getattr(hints,"scenario_" + name)()
                else:
                    getattr(overlay, "scenario_" + name)()
            except Exception:
                if overlay.ie.LAST[0] is not None:
                    print(overlay.ie.LAST[0].screen.text())
                raise
    print("Text overlay tests passed")
