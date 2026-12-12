"""Regression tests against the optimized binary and a real terminal."""
import fcntl
import os
from pathlib import Path
import signal
import struct
import tempfile
import termios
import unittest

from pty_session import Session, Screen

SAVE, QUIT, ENTER = b"\x13", b"\x11", b"\r"
UNDO, REDO, COPY, CUT, PASTE = b"\x1a", b"\x19", b"\x03", b"\x18", b"\x16"
ALL, ESC = b"\x01", b"\x1b"
END, HOME, DOWN, UP = b"\x1b[F", b"\x1b[H", b"\x1b[B", b"\x1b[A"
SHIFT_END, CTRL_END = b"\x1b[1;2F", b"\x1b[1;5F"


class EditorTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.file = self.home / "note.txt"

    def start(self, *args, rows=24, cols=100):
        self.s = s = Session(str(self.home), [str(p) for p in args], rows, cols)
        self.addCleanup(s.close)
        self.expect("Quit")
        return s

    def expect(self, text):
        self.assertTrue(self.s.wait_screen(text, 2), f"{text!r} missing\n{self.s.screen.text()}")

    def send(self, keys, expect=None):
        self.s.send(keys)
        if expect is not None:
            self.expect(expect)

    def exit(self, keys=QUIT):
        self.s.send(keys)
        self.assertTrue(self.s.wait_exit(2), self.s.screen.text())
        self.assertEqual(self.s.status, 0)
        self.assertIn(b"\x1b[?1049l", self.s.received)
        self.assertIn(b"\x1b[?2004l", self.s.received)
        self.assertIn(b"\x1b[?25h", self.s.received)

    def test_save_discard_and_restore_terminal(self):
        self.file.write_bytes(b"one\ntwo\nthree\n")
        s=self.start("--line-numbers", self.file)
        self.expect("  1 one")
        self.assertFalse(termios.tcgetattr(s.fd)[3] & (termios.ICANON|termios.ECHO|termios.ISIG))
        self.send(b"X"+SAVE, "Saved")
        self.send(b"\x04"+QUIT, "Unsaved Changes")
        self.expect("  2 Xone")
        self.exit(b"\t\r")
        self.assertEqual(self.file.read_bytes(), b"Xone\ntwo\nthree\n")
        self.assertTrue(termios.tcgetattr(s.fd)[3] & termios.ICANON)

    def test_signal_restores_terminal(self):
        s=self.start()
        os.kill(s.pid, signal.SIGTERM)
        self.assertTrue(s.wait_exit(2))
        self.assertIn(b"\x1b[?1049l", s.received)
        self.assertTrue(termios.tcgetattr(s.fd)[3] & termios.ECHO)

    def test_unicode_paste_and_round_trip(self):
        self.file.write_bytes(b"\xef\xbb\xbfhi\r\nsecond")
        self.start(self.file)
        self.send(END+b"\x1b[200~"+"λ界\r\n🌐é".encode()+b"\x1b[201~", "hiλ界")
        self.expect("🌐é")
        self.send(UNDO+REDO+SAVE, "Saved")
        self.exit()
        self.assertEqual(self.file.read_bytes(),"\ufeffhiλ界\r\n🌐é\r\nsecond".encode())

    def test_save_as_and_cancel_quit(self):
        self.start()
        self.send(b"new text"+QUIT, "Unsaved Changes")
        self.send(ESC)
        self.assertTrue(self.s.until(lambda: not self.s.screen.has("Unsaved Changes"),2))
        self.send(QUIT+ENTER, "Save As")
        self.exit(b"note.txt"+ENTER)
        self.assertEqual(self.file.read_bytes(),b"new text\n")

    def test_stale_save(self):
        self.file.write_text("old")
        self.start(self.file)
        self.send(b"edit", "editold")
        self.file.write_text("external data")
        self.send(SAVE,"Confirm Overwrite")
        self.assertEqual(self.file.read_text(),"external data")
        self.send(ENTER,"Saved")
        self.exit()
        self.assertEqual(self.file.read_text(),"editold")

    def test_switch_and_clipboard(self):
        self.file.write_text("copy me\nmore")
        other=self.home/"empty.txt"
        self.start(self.file,other)
        self.expect("[1/2] note.txt")
        self.send(SHIFT_END+COPY+b"\x1b."+PASTE+SAVE,"Saved")
        self.expect("[2/2] empty.txt")
        self.send(b"\x1b,"+ALL+CUT+UNDO, "more")
        self.exit()
        self.assertEqual(other.read_bytes(),b"copy me\n")
        self.assertEqual(self.file.read_text(),"copy me\nmore")

    def test_find_and_replace_all(self):
        self.file.write_text("cat category cat\ncat")
        self.start(self.file)
        self.send(b"\x06cat", "4 matches")
        self.send(b"\t\t ", "3 matches")
        self.send(ENTER, "Match 1 of 3")
        self.send(b"\x1bOR", "Match 2 of 3")
        self.send(b"\x12", "Replace All")
        self.send(b"\tfox\t\t\t\r", "Replaced 4 matches")
        self.expect("fox foxegory fox")
        self.send(UNDO, "cat category cat")
        self.exit()

    def test_multiline_replace(self):
        self.file.write_bytes(b"AB\nCD\nAB\nCD")
        self.start(self.file)
        self.send(b"\x12AB\x1b[13;2uCD\tZ\t\t\t\r","Replaced 2 matches")
        self.send(SAVE,"Saved")
        self.exit()
        self.assertEqual(self.file.read_bytes(),b"Z\nZ")

    def test_readonly_and_controls(self):
        self.file.write_bytes(b"a\x1b[2Jb\x01")
        s=self.start("--readonly",self.file)
        self.expect("a^[[2Jb^A")
        self.send(ALL+b"x"+CUT+SAVE,"read-only")
        self.exit()
        self.assertEqual(self.file.read_bytes(),b"a\x1b[2Jb\x01")
        self.assertNotIn(b"a\x1b[2Jb",s.received)

    def test_resize_wrap_and_scroll(self):
        self.file.write_text("".join(f"row {n:02} "+("x"*80)+"\n" for n in range(80)))
        s=self.start(self.file)
        self.send(CTRL_END,"Ln 80, Col 88")
        s.screen=Screen(14,70)
        fcntl.ioctl(s.fd,termios.TIOCSWINSZ,struct.pack("HHHH",14,70,0,0))
        self.expect("Ln 80, Col 88")
        self.send(b"\x1bz\x07"+b"3\r","Ln 3, Col 1")
        self.expect("row 02")
        self.exit()


if __name__=="__main__":
    unittest.main(verbosity=2)
