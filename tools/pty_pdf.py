"""Real-terminal PDF checks with temporary configuration for each session."""
import base64
import os
from pathlib import Path
import re
import shutil
import sys

sys.dont_write_bytecode = True
from pdf_selection import pdf

ref = Path(os.environ.get("REFERENCE", "../cmedit")).resolve()
sys.path.insert(0, str(ref / "docs/plans/bench"))
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"):
    os.environ.pop(key, None)
import pty_pdf as suite
import pty_pdfstrip as strip

suite.pj.BINARY = str(Path("cmedit-rs").resolve())
original = strip.setup


def setup(*args, **kwargs):
    home, path = original(*args, **kwargs)
    (Path(home) / ".config/cmedit-rs").symlink_to("cmedit", target_is_directory=True)
    return home, path


strip.setup = setup


def partial_ligature():
    for kitty in (False, True):
        home, path = setup("pdf-fit = width\npdf-view = page\n")
        try:
            # A single font code maps to U+FB03. At 952 px / 612 pt
            # the complete advance covers columns 15 through 26.
            Path(path).write_bytes(pdf("BT /L 90 Tf 72 700 Td (A) Tj ET"))
            s = strip.RawSession(home, [path], rows=40, cols=120)
            try:
                if kitty:
                    strip.kitty_replies(s)
                    strip.check(s.until(lambda: strip.PLACE_AT.search(bytes(s.raw)), 10),
                                "PDF strip did not appear")
                else:
                    strip.check(s.until(lambda: strip.picture_cells(s.screen) > 20, 10),
                                "no portable PDF rendering")
                strip.check(s.wait_screen("Width 100%", 5), "expected fit width")
                s.send(b"s")
                strip.check(s.wait_screen("Select", 5), "selection tool unavailable")
                for x0, x1, expected in [(23, 26, b"i"), (18, 15, b"f"), (13, 28, b"ffi")]:
                    strip.drag(s, x0, 4, x1, 12)
                    strip.mouse(s, 0, x1, 12, release=True)
                    strip.check(s.wait_screen("Selected", 5), "partial selection missed")
                    start = len(s.raw)
                    s.send(b"\x03")
                    clipboard = re.compile(rb"\x1b\]52;c;([A-Za-z0-9+/=]+)")
                    strip.check(s.until(lambda: clipboard.search(bytes(s.raw[start:])), 5),
                                "no OSC 52 copy in the isolated session")
                    captured = base64.b64decode(clipboard.search(bytes(s.raw[start:])).group(1))
                    strip.check(captured == expected, f"expected {expected!r}, copied {captured!r}")
                s.send(strip.CTRL_Q)
                strip.check(s.wait_exit(5), "quit timed out")
                print("Kitty" if kitty else "Silent terminal", "copied i, f and ffi")
            finally:
                s.close()
        finally:
            shutil.rmtree(home, ignore_errors=True)


if __name__ == "__main__":
    if not sys.argv[1:]:
        sys.exit(suite.main())
    if sys.argv[1] == "strip":
        strip.main()
    if sys.argv[1] == "ligature":
        sys.exit(partial_ligature())
    for name in sys.argv[1:]:
        label = "scenario_" + name
        print(name, flush=True)
        (getattr(suite, label, None) or getattr(strip, label))()
