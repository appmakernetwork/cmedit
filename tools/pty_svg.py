"""Exercise the original PTY scenarios without changing its checkout."""
import os
from pathlib import Path
import shutil
import sys
import tempfile

sys.dont_write_bytecode = True
ref = Path(os.environ.get("REFERENCE", "../cmedit-haskell")).resolve()
sys.path.insert(0, str(ref / "docs/plans/bench"))
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"):
    os.environ.pop(key, None)
import pty_svg as suite

suite.pj.BINARY = str(Path("cmedit").resolve())


def limited_memory():
    """Exercise startup and worker allocations under a Linux address-space limit."""
    prlimit = shutil.which("prlimit")
    if not sys.platform.startswith("linux") or not prlimit:
        print("Skipping limited-memory PTY (requires Linux prlimit)")
        return
    with tempfile.TemporaryDirectory() as home:
        path = suite.write(home, "limited.svg", suite.big_svg(12000))
        binary = suite.pj.BINARY
        suite.pj.BINARY = prlimit
        try:
            session = suite.RawSession(home, ["--as=67108864", "--core=0:0", "--", binary, path],
                                       rows=suite.ROWS, cols=suite.COLS)
        finally:
            suite.pj.BINARY = binary
        try:
            # Leave every probe unanswered until the portable frame is visible.
            assert session.until(lambda: suite.picture_cells(session.screen) > 50, 20)
            assert not suite.PLACE.search(session.raw)
            suite.kitty_replies(session)
            assert session.until(lambda: suite.PLACE.search(session.raw) is not None, 20)
            session.send(suite.CTRL_Q)
            assert session.wait_exit(5) and session.status == 0
        finally:
            session.close()
        print("SVG fallback and graphics under a 64 MiB address-space limit passed")


def edit_roundtrip():
    with tempfile.TemporaryDirectory() as home:
        path = Path(suite.write(home, "drawing.svg", suite.ICON))
        updated = suite.ICON.replace('width="48"', 'width="80"', 1)
        session = suite.RawSession(home, [str(path)], rows=suite.ROWS, cols=suite.COLS)
        try:
            assert session.wait_screen("SVG 48×48", 5)
            session.send(suite.ALT_T)
            assert session.wait_screen("<circle", 5)
            session.send(b"\x01\x1b[200~" + updated.rstrip().encode() + b"\x1b[201~")
            assert session.wait_screen('width="80"', 5)
            session.send(suite.ALT_T)
            assert session.wait_screen("SVG 80×48", 5)
            session.send(b"x\x7f\x1a")
            assert session.wait_screen("SVG 48×48", 5)
            session.send(b"\x19")
            assert session.wait_screen("SVG 80×48", 5)
            session.send(b"\x13")
            assert session.until(lambda: path.read_text().strip() == updated.strip(), 5)
            session.send(suite.CTRL_Q)
            assert session.wait_exit(5)
        finally:
            session.close()
        print("SVG edit, undo, redo and save passed")


def source_fallback():
    with tempfile.TemporaryDirectory() as home:
        config = Path(home) / ".config" / "cmedit" / "config"
        config.parent.mkdir(parents=True)
        config.write_text("svg-view = source\n")
        path = suite.write(home, "draft.svg", "<svg width='5'><circle></svg>")
        session = suite.RawSession(home, [path], rows=suite.ROWS, cols=suite.COLS)
        try:
            assert session.wait_screen("<circle", 5)
            session.send(suite.ALT_T)
            assert session.wait_screen("Cannot show this SVG", 5)
            assert "<circle" in session.screen.text()
            session.send(suite.CTRL_Q)
            assert session.wait_exit(5)
        finally:
            session.close()
        print("SVG source preference and invalid source fallback passed")


if __name__ == "__main__":
    if sys.argv[1:]:
        for name in sys.argv[1:]:
            (globals().get(name) or getattr(suite, "scenario_" + name))()
    else:
        failures = suite.main()
        edit_roundtrip()
        source_fallback()
        limited_memory()
        sys.exit(failures)
