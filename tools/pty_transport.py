"""Run the reference Kitty transport suite plus exact pixel comparisons."""
import os
from pathlib import Path
import sys
import tempfile
import zlib

sys.dont_write_bytecode = True
reference = Path(os.environ.get("REFERENCE", "../cmedit")).resolve()
sys.path.insert(0, str(reference / "docs/plans/bench"))
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "CMEDIT_SOCKET",
            "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "DBUS_SESSION_BUS_ADDRESS"):
    os.environ.pop(key, None)
import pty_gfx_transport as suite

suite.pj.BINARY = str(Path("cmedit-rs").resolve())


def roundtrip():
    with tempfile.TemporaryDirectory() as home:
        path = suite.write(home, "icon.svg", suite.ICON)
        s = suite.RawSession(home, [path], rows=suite.ROWS, cols=suite.COLS)
        try:
            assert s.until(lambda: suite.find_probe(s.raw, 33), 5)
            header, probe = suite.find_probe(s.raw, 33)
            assert header["o"] == "z" and len(probe) < 128
            assert probe[2] & 7 == 5 and zlib.decompress(probe) == bytes(192)
            # An unsolicited local OK cannot enable shared memory.
            s.send(b"\x1b_Gi=32;OK\x1b\\\x1b_Gp=1,i=31;OK\x1b\\\x1b[6;16;8t")
            assert s.until(lambda: suite.extract_placements(s.raw), 5)
            kv, pixels, raw = suite.extract_placements(s.raw)[-1]
            assert kv.get("t", "d") == "d" and "o" not in kv
            assert len(pixels) == int(kv["s"]) * int(kv["v"]) * 4
            assert suite.find_probe(s.raw, 32)

            def reopen(reply):
                mark = len(s.raw)
                s.send(reply + b"\x1bf")
                assert s.until(lambda: b"Ga=d,d=A" in s.raw[mark:], 2)
                s.send(b"\x1b")
                available = lambda: suite.extract_placements(s.raw[mark:])
                assert s.until(available, 5)
                return available()[-1]

            kv, compressed, remote = reopen(b"\x1b_Gi=33,I=7;OK\x1b\\")
            assert kv["o"] == "z" and compressed[2] & 7 == 5
            assert zlib.decompress(compressed) == pixels
            kv, name, local = reopen(b"\x1b_Gp=1,i=32;OK\x1b\\")
            assert kv["t"] == "s" and "o" not in kv
            path = Path("/dev/shm" + name.decode())
            assert path.parent == Path("/dev/shm") and path.name.startswith(f"cm-{s.pid}-")
            assert path.stat().st_mode & 0o077 == 0
            assert path.read_bytes() == pixels
            s.send(suite.CTRL_Q)
            assert s.wait_exit(5) and not path.exists() and not suite.shm_cm_objects(s.pid)
            print(f"SVG ({len(pixels):,} RGBA bytes) identical over raw, zlib and shm. "
                  f"Placement bytes {raw:,} / {remote:,} / {local:,}")
        finally:
            s.close()


if __name__ == "__main__":
    if sys.argv[1:]:
        for name in sys.argv[1:]:
            (roundtrip if name == "roundtrip" else getattr(suite, "scenario_" + name))()
    else:
        roundtrip()
        suite.main()
