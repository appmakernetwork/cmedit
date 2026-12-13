"""Exercise JPEG output and disk-change checks in a real, silent PTY."""
from hashlib import sha256
from pathlib import Path
import os
import shutil
import tempfile
import unittest

from PIL import Image
from pty_session import Session

SAVE_AS = b"\x1b[115;6u"


class Photo(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="cmedit-jpeg-")
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.path = self.home / "photo.jpg"
        shutil.copyfile("target/jpeg/big420.jpg", self.path)
        self.original = sha256(self.path.read_bytes()).digest()
        self.export = self.home / "copy.png"
        self.start()

    def start(self):
        self.s = Session(str(self.home), [self.path.name])
        self.addCleanup(self.s.close)
        self.assertTrue(self.s.wait_screen("6000×4753 JPEG", 8), self.s.screen.text())

    def finish(self):
        self.s.send(b"\x11")
        self.assertTrue(self.s.wait_exit(5))
        self.assertEqual(self.s.status, 0)
        self.assertNotIn(b"\x1b_Ga=T", self.s.received)
        self.assertEqual(sha256(self.path.read_bytes()).digest(), self.original)

    def test_deferred_output_cancel_and_full_pixels(self):
        s = self.s
        s.send(SAVE_AS + b"\x1b")
        self.assertTrue(s.wait_screen("Picture operation cancelled", 4), s.screen.text())
        s.pump(0.3)
        self.assertFalse(s.screen.has("Save Picture As"))
        s.send(SAVE_AS)
        self.assertTrue(s.wait_screen("Save Picture As", 8), s.screen.text())
        s.send(b"\x01" + str(self.export).encode() + b"\r")
        self.assertTrue(s.until(self.export.is_file, 35), s.screen.text())
        with Image.open(self.path) as src, Image.open(self.export) as dst:
            self.assertEqual(dst.size, src.size)
            for top in range(0, src.height, 96):
                r = (0, top, src.width, min(top+96, src.height))
                self.assertEqual(src.crop(r).convert("RGBA").tobytes(), dst.crop(r).convert("RGBA").tobytes())
        print(f"export {self.export.stat().st_size} bytes", flush=True)
        self.finish()
        self.s = Session(str(self.home), [self.export.name])
        self.addCleanup(self.s.close)
        self.assertTrue(self.s.wait_screen("6000×4753 PNG", 12), self.s.screen.text())
        status = Path(f"/proc/{self.s.pid}/status")
        if status.is_file():
            high = next(int(line.split()[1]) for line in status.read_text().splitlines()
                        if line.startswith("VmHWM:"))
            print(f"reopened PNG peak {high/1024:.1f} MiB", flush=True)
            # 109 MiB raster, plus editor and streaming buffers. A second
            # retained copy of the 71 MiB encoded file breaks this limit.
            self.assertLess(high, 170*1024)
        self.finish()

    def test_changed_source_never_exports_the_thumbnail(self):
        s = self.s
        stat = self.path.stat()
        os.utime(self.path, ns=(stat.st_atime_ns, stat.st_mtime_ns+2_000_000_000))
        s.send(SAVE_AS)
        self.assertTrue(s.wait_screen("changed since opening", 5), s.screen.text())
        self.assertFalse(s.screen.has("Save Picture As"))
        self.assertFalse(self.export.exists())
        s.send(b"\x1bfv")
        self.assertTrue(s.until(lambda: s.screen.has("Viewing image") and
                                not s.screen.has("changed since opening"), 7), s.screen.text())
        self.finish()

    def test_reopen_preserves_the_zoomed_view(self):
        s = self.s
        s.send(b"\x1b[<64;60;20M"*4)
        self.assertTrue(s.wait_screen("Zoom", 4), s.screen.text())
        s.pump(0.1)
        self.finish()
        self.start()
        self.assertTrue(self.s.wait_screen("Zoom", 3), self.s.screen.text())
        self.finish()


if __name__ == "__main__":
    unittest.main(verbosity=2)
