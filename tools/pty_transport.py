"""Run the reference Kitty transport suite plus exact pixel comparisons."""
import base64
import os
from pathlib import Path
import sys
import tempfile
import zlib

sys.dont_write_bytecode = True
reference = Path(os.environ.get("REFERENCE", "../cmedit-haskell")).resolve()
sys.path.insert(0, str(reference / "docs/plans/bench"))
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "CMEDIT_SOCKET",
            "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "DBUS_SESSION_BUS_ADDRESS"):
    os.environ.pop(key, None)
import pty_gfx_transport as suite

suite.pj.BINARY = str(Path("cmedit").resolve())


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


def uploads(raw):
    """Only return a=t uploads with all data packets present."""
    packets = iter(suite.APC_RE.finditer(raw))
    for packet in packets:
        header = suite.parse_kv(packet.group(1))
        if header.get("a") != "t":
            continue
        data = bytearray()
        while True:
            assert len(packet.group(2)) <= 4096
            data.extend(base64.b64decode(packet.group(2), validate=True))
            if suite.parse_kv(packet.group(1)).get("m") != "1":
                break
            packet = next(packets, None)
            if packet is None:
                return
        yield header, bytes(data)


def overlays():
    """Read terminal-owned text rows and PDF bands across both upgrades."""
    with tempfile.TemporaryDirectory() as home:
        text = suite.write(home, "text.md", "Sample\nA second row\n")
        pdf = reference / "cmedit-slides.pdf"
        cases = [(["--text-render=kitty", text], 2_100_000_000, 2_110_000_000)]
        if pdf.is_file():
            cases.append(([str(pdf)], 100_000, 1_000_000))
        for args, first, end in cases:
            expected = None
            for local in (False, True):
                s = suite.RawSession(home, args, rows=24, cols=100)
                try:
                    assert s.until(lambda: suite.find_probe(s.raw, 31), 5)
                    s.send(b"\x1b_Gi=31;OK\x1b\\\x1b_Gi=33;OK\x1b\\")
                    assert s.until(lambda: suite.find_probe(s.raw, 32), 5)
                    s.send((b"\x1b_Gi=32;OK\x1b\\" if local else b"\x1b_Gi=32;ENOENT\x1b\\")
                           + b"\x1b[6;16;8t\x1b[?62;22c")
                    # The initial frame can use ioctl cell metrics before
                    # the local reply is received. Change scale after it.
                    if args[-1] == str(pdf):
                        assert s.until(lambda: suite.extract_placements(s.raw), 10)
                        mark = len(s.raw)
                        s.send(b"w")
                    else:
                        assert s.until(lambda: any(first <= int(h["i"]) < end
                                                   for h, _ in uploads(s.raw)), 5)
                        mark = len(s.raw)
                        s.send(b"\x1b[61;5u")
                    def visible():
                        return [(h, b) for h, b in uploads(s.raw[mark:])
                                if first <= int(h["i"]) < end]
                    assert s.until(lambda: len(visible()) >= 2, 10), s.screen.text()
                    samples = []
                    for header, data in visible()[:2]:
                        if local:
                            assert header["t"] == "s" and "o" not in header
                            path = Path("/dev/shm" + data.decode())
                            assert path.name.startswith(f"cm-{s.pid}-")
                            data = path.read_bytes()
                        else:
                            assert header["o"] == "z" and data[2] & 7 == 5
                            data = zlib.decompress(data)
                        assert len(data) == int(header["s"]) * int(header["v"]) * 4
                        samples.append(data)
                    if local:
                        assert expected == samples, "changed pixels between transports"
                    else:
                        expected = samples
                    s.send(suite.CTRL_Q)
                    assert s.wait_exit(5) and not suite.shm_cm_objects(s.pid)
                finally:
                    s.close()
            print(f"{Path(args[-1]).suffix} overlays match over shared memory and zlib")


if __name__ == "__main__":
    if sys.argv[1:]:
        for name in sys.argv[1:]:
            (globals().get(name) or getattr(suite, "scenario_" + name))()
    else:
        roundtrip()
        overlays()
        suite.main()
