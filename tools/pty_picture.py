"""Run the original picture scenarios and inspect a live Rust clone preview."""
import re
import os
from pathlib import Path
import sys
import tempfile

sys.dont_write_bytecode = True
ref = Path(os.environ.get("REFERENCE", "../cmedit")).resolve()
sys.path.insert(0, str(ref / "docs/plans/bench"))
# Never overwrite the invoking user's desktop clipboard.
for key in ("DISPLAY", "WAYLAND_DISPLAY", "PTY_IMAGEEDIT_KEEP", "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "DBUS_SESSION_BUS_ADDRESS", "CMEDIT_SOCKET"):
    os.environ.pop(key, None)
reference = sys.argv[1:2] == ["--reference"]
if reference:
    del sys.argv[1]
os.environ["CMEDIT_BIN"] = str(ref / "cmedit" if reference else Path("cmedit-rs").resolve())
import pty_imageedit as ie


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
    cases["liveclone"] = live_clone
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
