"""Run the original picture scenarios and inspect a live Rust clone preview."""
import re
import os
from pathlib import Path
import sys
import tempfile
import termios
import time

sys.dont_write_bytecode = True
ref = Path(os.environ.get("REFERENCE", "../cmedit-haskell")).resolve()
sys.path.insert(0, str(ref / "docs/plans/bench"))
# Never overwrite the invoking user's desktop clipboard.
for key in ("DISPLAY", "WAYLAND_DISPLAY", "PTY_IMAGEEDIT_KEEP", "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "DBUS_SESSION_BUS_ADDRESS", "CMEDIT_SOCKET"):
    os.environ.pop(key, None)
reference = sys.argv[1:2] == ["--reference"]
if reference:
    del sys.argv[1]
os.environ["CMEDIT_BIN"] = str(ref / "cmedit" if reference else Path("cmedit").resolve())
import pty_imageedit as ie


def cancel_export():
    """Cancel the reference 12 MP edit during a real write. A fixed 30 ms
    delay can now put Escape after the atomic rename on a fast machine."""
    with tempfile.TemporaryDirectory(dir=ie.WORK) as home:
        folder = Path(home)
        source, target = folder/"big.png", folder/"out.png"
        ie.make_picture(source, size=(4000, 3000))
        original, mtime = source.read_bytes(), source.stat().st_mtime_ns
        s = ie.session(home, [str(source)], ie.KITTY_REPLY)
        try:
            assert s.until(lambda: ie.PLACE.search(bytes(s.raw)), 30), "no Kitty placement"
            ie.wait_quiet(s)
            ie.enter_edit(s)
            box = ie.kitty_box(bytes(s.raw))
            ie.key(s, b"r")
            a, b = (box.at(*p) for p in ie.RECT)
            ie.drag(s, a, b)
            ie.release(s, b)
            ie.wait_quiet(s)
            ie.key(s, ie.CTRL_S)
            assert s.wait_screen("Replace Picture", 5)
            ie.key(s, ie.TAB, .05)
            s.send(ie.ENTER)
            # Look for the Rust writer's actual neighbouring file. Do not
            # count a cancellation of the confirmation dialog or a queued job.
            pending = f".cmedit-{s.pid}-*.tmp"
            deadline = time.monotonic() + 5
            while not any(p.stat().st_size for p in folder.glob(pending)):
                assert time.monotonic() < deadline, "never saw an in-progress PNG write"
                time.sleep(.001)
            s.send(ie.ESC)
            assert ie.wait_status(s, "Cancelled", 20), ie.status_row(s)
            s.pump(3)
            assert source.stat().st_mtime_ns == mtime, "cancelled write touched the source"
            assert not list(folder.glob(pending)), "cancelled write left a temporary file"
            ie.save_as(s, str(target))
            assert ie.wait_file(str(target), timeout=60)
            assert ie.wait_status(s, "Saved out.png", 60), ie.status_row(s)
            assert source.read_bytes() == original
            fmt, image = ie.load_rgb(str(target))
            assert fmt == "PNG" and image.size == (4000, 3000)
            assert not list(folder.glob(pending))
            print("  cancelled after first output bytes, original intact, next PNG saved")
            ie.key(s, ie.ESC)
            ie.key(s, ie.CTRL_Q)
            assert s.wait_exit(10)
        finally:
            s.close()


def mouse_modes():
    """Reproduce editing a picture, returning to cells and moving the mouse."""
    with tempfile.TemporaryDirectory(dir=ie.WORK) as home:
        source = os.path.join(home, "picture.png")
        ie.make_picture(source)
        s = ie.session(home, [source], ie.KITTY_REPLY)
        try:
            def check_raw():
                flags, _, _, local = termios.tcgetattr(s.fd)[:4]
                assert not flags & (termios.IXON | termios.ICRNL)
                assert not local & (termios.ICANON | termios.ECHO | termios.ISIG)

            assert s.until(lambda: ie.PLACE.search(bytes(s.raw)), 10)
            check_raw()
            for _ in range(2):
                ie.key(s, b"e")
                assert s.until(lambda: ie.pixel_live(s), 5)
                check_raw()
                mark = len(s.raw)
                ie.key(s, b"e")
                assert s.until(lambda: s.px_answers[-1] == 2, 5)
                assert ie.PIXEL_OFF + b"\x1b[?1006h" + ie.PIXEL_QUERY in s.raw[mark:]
                check_raw()

            ie.key(s, b"\x0e")  # Ctrl+N
            assert s.until(lambda: "untitled" in ie.status_row(s), 5)
            # Legacy motion bytes recorded from Ghostty, including a split
            # packet. They must neither type into nor dirty the new document.
            s.send(b"\x1b[MCF-\x1b[MC")
            s.send(b"H-\x1b[MCI-" + ie.mouse(35, 54, 16))
            assert ie.wait_quiet(s, .1)
            assert "CF-" not in s.screen.text() and "Col 1" in ie.status_row(s)
            s.send(ie.mouse(0, 4, 1) + ie.mouse(0, 4, 1, True))
            assert s.until(lambda: "Save As" in s.screen.text(), 5)
            check_raw()
            ie.key(s, b"\x1b")
            ie.key(s, ie.CTRL_Q)
            assert s.wait_exit(5), "mouse motion marked the new document dirty"
        finally:
            s.close()


def live_clone():
    """Reconstruct the preview using its actual upload and placement, then
    compare the resulting pixels to the file saved after releasing the drag."""
    from pty_transport import uploads
    with tempfile.TemporaryDirectory(dir=ie.WORK) as home:
        source = os.path.join(home, "live.png")
        target = os.path.join(home, "committed.png")
        ie.make_clone_picture(source)
        s = ie.session(home, [source], ie.KITTY_REPLY)
        try:
            assert s.until(lambda: ie.PLACE.search(bytes(s.raw)), 12)
            ie.wait_quiet(s, .12)
            ie.enter_edit(s)
            box = ie.kitty_box(bytes(s.raw))
            assert (box.w, box.h) == (ie.PIC_W, ie.PIC_H)
            ie.key(s, b"s" + b"]" * 18)
            ie.alt_click(s, box.at(.25, .50))
            assert ie.wait_status(s, "Source set", 5)
            ie.wait_quiet(s, .12)
            mark = len(s.raw)
            end = box.at(.79, .53)
            ie.drag(s, box.at(.75, .50), end, steps=7)
            assert ie.wait_quiet(s, .20)
            raw = bytes(s.raw[mark:])
            assert not ie.PLACE.search(raw), "a drag uploaded the base again"
            frames = [(h, data) for h, data in uploads(raw) if h.get("i") == "99970"]
            assert frames, "no clone preview"
            h, data = frames[-1]
            w, height = int(h["s"]), int(h["v"])
            assert len(data) == 4*w*height and w*height < box.w*box.h//4
            placements = list(re.finditer(
                rb"\x1b\[(\d+);(\d+)H\x1b_Ga=p,[^;\\]*?i=99970,p=1,c=(\d+),r=(\d+),z=2", raw))
            assert len(placements) == len(frames)
            y, x, cols, rows = map(int, placements[-1].groups())
            cw, ch = ie.CELL
            assert (w, height) == (cols*cw, rows*ch)
            preview = ie.PILImage.frombytes("RGBA", (w, height), data)
            with ie.PILImage.open(source) as pic:
                visible = pic.convert("RGBA")
            visible.alpha_composite(preview, ((x-1)*cw-box.x, (y-1)*ch-box.y))
            assert (240, 200, 30, 255) in preview.getdata()
            assert (30, 110, 220, 255) in preview.getdata()
            ie.release(s, end)
            assert ie.wait_status(s, "Clone applied", 12)
            ie.save_as(s, target)
            assert ie.wait_file(target)
            with ie.PILImage.open(target) as saved:
                assert saved.convert("RGBA").tobytes() == visible.tobytes()
            print(f"  {len(frames)} drafts, last {w}×{height} on {box.w}×{box.h}, "
                  "visible colours equal the committed PNG")
            ie.quit_unsaved(s)
        finally:
            s.close()


cases = {name: fn for name, _, fn in ie.SCENARIOS}
if not reference:
    cases["cancel"] = cancel_export
    cases["liveclone"] = live_clone
    cases["mouse_modes"] = mouse_modes
default = [name for name in cases if name not in ie.OPTIONAL]
if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as root:
        ie.WORK = root
        for name in sys.argv[1:] or default:
            print(f"PTY picture {name}", flush=True)
            try:
                cases[name]()
            except Exception:
                if ie.LAST[0] is not None:
                    print(ie.LAST[0].screen.text())
                raise
    print("Picture tests passed")
