"""Regression tests against the optimized binary and a real terminal."""
import fcntl
import os
import re
from pathlib import Path
import signal
import struct
import tempfile
import termios
import time
import unittest

from pty_session import Session, Screen

SAVE, QUIT, ENTER = b"\x13", b"\x11", b"\r"
UNDO, REDO, COPY, CUT, PASTE = b"\x1a", b"\x19", b"\x03", b"\x18", b"\x16"
ALL, ESC = b"\x01", b"\x1b"
END, HOME, DOWN, UP = b"\x1b[F", b"\x1b[H", b"\x1b[B", b"\x1b[A"
SHIFT_END, CTRL_END = b"\x1b[1;2F", b"\x1b[1;5F"


def mouse(x, y, button=0, pressed=True):
    return f"\x1b[<{button};{x+1};{y+1}{'M' if pressed else 'm'}".encode()

def click(x, y, button=0):
    return mouse(x,y,button)+mouse(x,y,button,False)


class EditorTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.file = self.home / "note.txt"

    def start(self, *args, rows=24, cols=100, cell=(8, 16)):
        self.s = s = Session(str(self.home), [str(p) for p in args], rows, cols, cell=cell)
        self.addCleanup(s.close)
        self.expect("Editor" if any(Path(a).is_dir() for a in args) else "Quit")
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

    def test_unicode_width_cursor_mouse_and_save(self):
        # Reference positions from the same PTY with CMeDit 0.17.0. Read the
        # editor's final CUP, independent of how the test screen draws marks.
        lines = ["a\u0301界b", "a\u20dd界b", "a\u1ab0界b", "a\u1dc0界b",
                 "a\u2028bca", "a\u2029bca", "漢字\tπ", "\u0301x"]
        self.file.write_text("\n".join(lines) + "\n")
        s = self.start("--tab-width", "4", self.file)
        for y, x in enumerate((4, 5, 5, 5, 5, 5, 9, 2), 1):
            self.send(END if y == 1 else DOWN + END)
            self.assertTrue(s.until(lambda: (s.screen.cy, s.screen.cx) == (y, x), 2),
                            s.screen.text())
        self.send(click(2, 2) + b"Z" + SAVE, "Saved")
        lines[1] = "a\u20ddZ界b"
        self.assertEqual(self.file.read_text(), "\n".join(lines) + "\n")
        self.exit()

    def test_lint_cancellation_save_and_navigation(self):
        source=self.home/"sample.py"
        source.write_text("first\nsecond\n")
        tools=self.home/"bin"
        tools.mkdir()
        ruff=tools/"ruff"
        ruff.write_text("""#!/usr/bin/python3
import os,sys,time
from pathlib import Path
text=sys.stdin.read()
Path('received').write_text(text)
if text.startswith('first'):
    Path('first-pid').write_text(str(os.getpid()))
    time.sleep(6)
    print('sample.py:1:1: E999 stale')
else:
    print('sample.py:2:2: F401 [*] unused import')
    print('sample.py:1:2: E999 broken')
""")
        ruff.chmod(0o700)
        flake=tools/"flake8"
        flake.write_text("#!/bin/sh\ntouch flake-ran\n")
        flake.chmod(0o700)
        marker=self.home/"first-pid"
        self.s=s=Session(str(self.home),[str(source)],24,110,extra_env={"PATH":str(tools)+":/usr/bin:/bin"})
        self.addCleanup(s.close)
        self.assertTrue(s.until(marker.exists,3),s.screen.text())
        pid=int(marker.read_text())
        self.send(b"x"+SAVE,"ruff: 1E 1W")
        self.assertIn(b"\x1b[0;4m", s.received)
        self.assertNotIn(b"4:3", s.received)
        self.assertNotIn(b";58:", s.received)
        before = len(s.received)
        self.send(b"\x1bP>|Ghostty 1.3.1\x1b\\")
        self.assertTrue(s.until(lambda: b"4:3;58:5:1m" in s.received[before:]
                               and b"4:3;58:5:3m" in s.received[before:], 2))
        self.assertFalse((self.home/"flake-ran").exists())
        self.assertFalse(Path(f"/proc/{pid}").exists())
        self.assertEqual((self.home/"received").read_text(),"xfirst\nsecond")
        self.send(HOME,"Ln 1, Col 1")
        self.send(b"\x1b[19~","Ln 1, Col 2")
        self.expect("E999 broken")
        self.send(b"\x1b[19~","Ln 2, Col 2")
        self.expect("F401 unused import")
        self.send(b"\x1b[19;2~","Ln 1, Col 2")
        self.exit()

    def test_disabled_lint_does_not_start_a_process(self):
        source=self.home/"one.py"
        source.write_text("hello")
        tool=self.home/"ruff"
        tool.write_text("#!/bin/sh\necho started > started\n")
        tool.chmod(0o700)
        config=self.home/".config/cmedit-rs"
        config.mkdir(parents=True)
        (config/"config").write_text("lint=off\n")
        self.s=s=Session(str(self.home),[str(source)],24,110,extra_env={"PATH":str(self.home)})
        self.addCleanup(s.close)
        self.expect("hello")
        self.send(b"x"+SAVE,"Saved")
        s.pump(.75)
        self.assertFalse((self.home/"started").exists())
        self.exit()

    def test_cancel_startup_index_and_open_replacement(self):
        # A sparse file keeps the pager busy without allocating a huge fixture.
        big=self.home/"index.log"
        with big.open("wb") as out:
            out.write(b"line\n"*2000)
            out.truncate(1024**3)
        self.file.write_text("replacement\n")
        self.s=s=Session(str(self.home),[str(big)],24,110)
        self.expect("Loading index.log")
        self.send(ESC,"Open cancelled")
        self.send(b"\x0f\x0cnote.txt\r","replacement")
        s.pump(.4)
        self.assertFalse(s.screen.has("PAGED"))
        self.send(b"a"+SAVE,"Saved")
        self.exit()
        self.assertEqual(self.file.read_text(),"areplacement\n")

    def test_queued_startup_preserves_order_and_targets(self):
        other=self.home/"other.txt"
        self.file.write_bytes(b"a\nb\ntarget\n"+b"text row 12345\n"*175000)
        other.write_text("other document\n")
        s=self.start("+3",self.file,other)
        self.expect("Ln 3, Col 1")
        self.expect("[1/2] note.txt")
        self.send(b"\x1b.","other document")
        self.expect("[2/2] other.txt")
        self.exit()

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

    def test_live_settings_and_comments(self):
        self.file.write_text("Hello\nMore\n")
        cfg=self.home/".config/cmedit-rs/config"
        cfg.parent.mkdir(parents=True)
        cfg.write_text("# keep this\nline-numbers = off  # side\ncustom-key = keep\n")
        s=self.start(self.file)
        settings=b"\x1b[44;5u"
        right=b"\x1b[C"
        self.send(settings, "Tab width")
        self.send(DOWN*5+right, "  1 Hello")
        self.send(ESC)
        self.assertTrue(s.until(lambda: not s.screen.has("Settings") and not s.screen.has("  1 Hello"),2))
        self.assertIn("line-numbers = off",cfg.read_text())
        self.send(settings+DOWN*3+b"\x1b[1;3B","cherry-blossom")
        # Settings and View > Theme share the original seven-entry order.
        self.send(DOWN*5+ENTER, "midnight")
        self.assertTrue(s.until(lambda: b"48;2;13;16;33m" in s.received,2))
        self.send(DOWN*2+right+SAVE,"Settings saved")
        self.expect("  1 Hello")
        self.exit()
        self.assertIn("line-numbers = on  # side",cfg.read_text())
        self.assertIn("custom-key = keep",cfg.read_text())
        self.assertIn("theme = midnight",cfg.read_text())
        self.start(self.file)
        self.expect("  1 Hello")
        self.assertIn(b"48;2;13;16;33m",self.s.received)
        self.exit()

    def test_settings_text_controls_in_a_short_window(self):
        self.file.write_text("example\n")
        cfg = self.home / ".config/cmedit-rs/config"
        self.s = s = Session(str(self.home), [str(self.file)], rows=14, cols=61)
        self.addCleanup(s.close)
        self.expect("example")
        self.send(b"\x1bft", "Tab width")

        def control(label, value):
            def found():
                for y, row in enumerate(s.screen.grid):
                    line = "".join(row)
                    if label in line and value in line:
                        return line.index(value), y
            self.assertTrue(s.until(found, 2), s.screen.text())
            return found()

        self.send(ENTER)
        x, y = control("Tab width", "‹ 5 ›")
        self.assertFalse(cfg.exists())
        self.send(click(x, y))
        control("Tab width", "‹ 4 ›")
        x, y = control("Theme", "‹ auto ›")
        self.send(click(x + 2, y), "cherry-blossom")
        self.send(END + ENTER)
        control("Theme", "‹ graphite ›")
        self.send(DOWN + ENTER)
        control("Word wrap", "‹ on ›")
        self.send(ESC)
        self.assertTrue(s.until(lambda: not s.screen.has("Settings"), 2))
        self.assertFalse(cfg.exists())
        self.send(b"\x1bft" + END + DOWN + ENTER, "Settings saved")
        self.assertTrue(cfg.exists())
        self.exit()

    def test_configured_panel_key_survives_settings_and_drives_a_real_shell(self):
        cfg = self.home / ".config/cmedit-rs/config"
        cfg.parent.mkdir(parents=True)
        cfg.write_text("terminal-key = Shift+F5 # mine\nterminal-shell = /bin/sh\n"
                       "terminal-height = 37%\nterminal-integration = off\n"
                       "terminal-scrollback = 7601\nterminal-notify-after = 47\n")
        env = {"SHELL": "/bin/sh", "ENV": "", "BASH_ENV": "", "PS1": "shell-prompt$ "}
        self.s = s = Session(str(self.home), [str(self.file)], rows=30, cols=105, extra_env=env)
        self.addCleanup(s.close)
        self.expect("Quit")
        toggle = b"\x1b[15;2~"
        settings = b"\x1b[44;5u"
        self.send(toggle, "S+F5 Editor")
        self.expect("shell-prompt$")
        self.send(b"printf completed-%s check\r", "completed-check")
        self.send(toggle, "S+F5 Terminal")
        self.send(settings + END, "Notify after")
        self.expect("custom")
        self.send(SAVE, "Settings saved")
        for setting in ("terminal-key = shift+f5 # mine", "terminal-shell = /bin/sh",
                        "terminal-height = 37%", "terminal-scrollback = 7601", "terminal-notify-after = 47"):
            self.assertIn(setting, cfg.read_text())
        # Change to Alt+` and confirm the header and the running shell
        # switch together. No new shell is launched.
        # The advanced section follows Notify after. Locate the key by
        # its help text, so adding an unrelated setting cannot retarget us.
        self.send(settings + END, "Live statistics")
        for _ in range(20):
            self.send(UP)
            if s.wait_screen("Move between the editor and shell", .12):
                break
        self.expect("Move between the editor and shell")
        self.send(b"\x1b[1;3B" + HOME + DOWN + ENTER + SAVE, "A+` Terminal")
        self.assertIn("terminal-key = alt+` # mine", cfg.read_text())
        self.send(b"\x1b`", "A+` Editor")
        self.expect("completed-check")
        self.send(b"exit\r", "[exited 0]")
        self.send(b"\x04")
        self.assertTrue(s.until(lambda: not s.screen.has("exited 0"), 2))
        self.send(b"document" + SAVE, "Saved")
        self.exit()
        self.assertEqual(self.file.read_text(), "document\n")

    def test_theme_preview_wrapped_mouse_and_cancel(self):
        cfg = self.home / ".config/cmedit-rs/config"
        cfg.parent.mkdir(parents=True)
        cfg.write_text("theme = auto\n")
        s = self.start(rows=24,cols=80)
        self.send(b"\x1bvm", "Cherry Blossom")
        rows = s.screen.text().splitlines()
        top = next(i for i,r in enumerate(rows) if "Dark Terminal" in r)
        bottom = next(i for i,r in enumerate(rows) if "Graphite" in r)
        self.assertEqual(bottom, top+2)
        start = len(s.received)
        self.send(b"\x1b[C"*2)
        self.assertTrue(s.until(lambda: b"\x1b]12;rgb:20/20/20" in s.received[start:],2))
        self.send(ESC)
        self.assertTrue(s.until(lambda: not s.screen.has("Cherry Blossom"),2))
        self.send(b"\x1bvm","Cherry Blossom")
        self.send(click(rows[bottom].index("Graphite")+2,bottom))
        self.assertTrue(s.until(lambda: not s.screen.has("Cherry Blossom"),2))
        self.send(b"\x1bv","Theme: graphite")
        self.send(ESC)
        self.assertTrue(s.until(lambda: not s.screen.has("Theme: graphite"),2))
        self.exit()
        self.assertEqual(cfg.read_text(),"theme = auto\n")

    def test_deep_syntax_recovers_and_rechecks_after_edits(self):
        sql=self.home/"deep.sql"
        body="/* begin\n"+"inner piece\n"*64000+"SELECT final_field FROM deep_source;\n"
        sql.write_text(body)
        s=self.start("--theme","dark","+64002",sql)
        self.expect("SELECT final_field")
        # Repainting multiple adjacent comment lines reuses a single SGR.
        comment=re.compile(rb"\x1b\[0;3;90m(?:[^\x1b]|\x1b\[[0-9;]*H)*SELECT final_field FROM deep_source;")
        keyword=b"\x1b[0;1;35mSELECT"
        self.assertTrue(s.until(lambda:comment.search(s.received),3),bytes(s.received[-800:]))
        # Change only the distant opener. The previous state must not leak
        # into the new version or be reinstated after undo.
        self.send(b"\x1b[1;5H","/* begin")
        start=len(s.received)
        self.send(b"--"+CTRL_END, "SELECT final_field")
        self.assertTrue(s.until(lambda:keyword in s.received[start:],3))
        self.send(UNDO + b"\x1b[1;5H", "/* begin")
        start=len(s.received)
        self.send(CTRL_END,"SELECT final_field")
        self.assertTrue(s.until(lambda:comment.search(s.received,start),3))
        self.exit()
        self.assertEqual(sql.read_text(),body)

    def test_markdown_theme_uses_emphasis_and_links(self):
        doc=self.home/"markup.md"
        doc.write_text("**bold** *italic* `code` [shown](target)\n")
        s=self.start("--theme","dark",doc)
        self.expect("[shown](target)")
        for span in [b"\x1b[0;1m**bold**",b"\x1b[0;3m*italic*",b"\x1b[0;32m`code`",b"\x1b[0;4;34m[shown](target)"]:
            self.assertIn(span,s.received)
        self.exit()

    def test_auto_theme_reply(self):
        # The current gutter number is yellow on dark backgrounds
        # and bold blue on light. Footer keycaps use explicit colours.
        s=self.start("--line-numbers")
        self.assertIn(b"\x1b[0;93m",s.received)
        self.assertIn(b"\x1b]11;?",s.received)
        count=len(s.received)
        self.send(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\")
        self.assertTrue(s.until(lambda: b"\x1b[0;1;34m" in s.received[count:],2))
        self.send(b"abc"+SAVE, "Save As")
        self.exit(b"test.txt"+ENTER+QUIT)
        self.assertEqual((self.home/"test.txt").read_text(),"abc\n")

    def test_system_clipboard_isolated_helpers(self):
        programs=self.home/"bin"
        programs.mkdir()
        target=self.home/"scratch-clipboard"
        copy=programs/"wl-copy"
        copy.write_text('#!/bin/sh\n/bin/cat > "$HOME/scratch-clipboard"\n')
        paste=programs/"wl-paste"
        paste.write_text('#!/bin/sh\n[ "$1" = "--no-newline" ] || exit 2\n/bin/cat "$HOME/scratch-clipboard"\n')
        for p in [copy,paste]:
            p.chmod(0o700)
        self.file.write_text("λ 你好")
        self.s=s=Session(str(self.home),[self.file.name],extra_env={
            "WAYLAND_DISPLAY":"isolated","PATH":str(programs)})
        self.addCleanup(s.close)
        self.expect("λ 你好")
        self.send(ALL+COPY,"Copied")
        self.assertEqual(target.read_text(),"λ 你好")
        target.write_text("pasted from helper")
        self.send(PASTE, "pasted from helper")
        self.send(SAVE,"Saved")
        self.exit()
        self.assertEqual(self.file.read_text(),"pasted from helper")

    def test_clipboard_timeout_keeps_internal_copy(self):
        paste=self.home/"wl-paste"
        paste.write_text('#!/bin/sh\nexec /bin/sleep 15\n')
        paste.chmod(0o700)
        self.file.write_text("XY")
        self.s=s=Session(str(self.home),[self.file.name],extra_env={
            "WAYLAND_DISPLAY":"isolated","PATH":str(self.home)})
        self.addCleanup(s.close)
        self.expect("XY")
        self.send(ALL+COPY,"Copied")
        self.assertIn(b"\x1b]52;c;WFk=\x07",s.received)
        self.send(END+PASTE,"XYXY")
        self.exit(SAVE+QUIT)

    def test_caret_paste_menu_uses_current_clipboard_and_keeps_empty_menu_closed(self):
        clip = self.home/"scratch-clipboard"
        clip.write_bytes(b"")
        helper = self.home/"wl-paste"
        helper.write_text('#!/bin/sh\nexec /bin/cat "$HOME/scratch-clipboard"\n')
        helper.chmod(0o700)
        self.file.write_text("abc")
        self.s = s = Session(str(self.home), [self.file.name], extra_env={
            "WAYLAND_DISPLAY": "isolated", "PATH": str(self.home)})
        self.addCleanup(s.close)
        self.expect("abc")
        self.send(click(1,1,2), "Ln 1, Col 2")
        self.send(click(1,1,2), "Clipboard is empty")
        clip.write_text("old")
        self.send(click(1,1,2), "Ctrl+V")
        clip.write_text("最新")
        self.send(ENTER, "a最新bc")
        self.exit(SAVE+QUIT)
        self.assertEqual(self.file.read_text(), "a最新bc")

    def test_definition_walk_and_return(self):
        p=self.home/"util.py"
        p.write_text("def helper(x):\n    return x\n\nhelper(1)\n")
        sql=self.home/"func.sql"
        sql.write_text("-- SQL\nCREATE FUNCTION helper()\n")
        self.start("+4",p)
        self.send(b"\x1b[24~","Go to Definition")
        self.expect("util.py:1")
        self.expect("func.sql:2")
        self.expect("2 results")
        self.send(DOWN+ENTER,"CREATE FUNCTION helper()")
        self.send(b"\x1b[1;3D","helper(1)")
        self.expect("Ln 4")
        self.send(click(2,4,16),"Go to Definition")
        self.expect("2 results")
        self.send(ESC)
        self.assertTrue(self.s.until(lambda: not self.s.screen.has("Go to Definition"),2))
        self.exit()

    def test_definition_end_home_filter_and_cap(self):
        p=self.home/"many.py"
        p.write_text("marker()\n"+"".join(f"def marker(): return {i:04d}\n" for i in range(2090)))
        self.start(p)
        self.send(b"\x1b[24~","2048 matches · partial scan")
        self.send(END,"many.py:2049")
        self.expect("return 2047")
        self.assertFalse(self.s.screen.has("many.py:2050"))
        self.send(HOME,"many.py:2 ")
        self.send(b"defmarker","2048 matches · partial scan")
        self.send(END,"return 2047")
        self.send(ALL+b"\x7f"+END+ENTER,"Ln 2049")
        self.exit()

    def test_definition_parent_unicode_and_changed_file(self):
        (self.home/"unrelated.sql").write_text("create procedure éclair()\n")
        project = self.home/"workspace"
        project.mkdir()
        p=project/"test.py"
        p.write_text("éclair(2)\n")
        dest=project/("nested folder "*5+"defs.sql")
        dest.write_text("-- with unicode\nCREATE FUNCTION 界.ÉCLAIR()\n")
        self.start(p)
        self.send(b"\x1b[24~","defs.sql:2")
        self.expect("CREATE FUNCTION 界.ÉCLAIR()")
        self.expect("1 result")
        self.assertFalse(self.s.screen.has("unrelated.sql"))
        dest.write_text("-- moved\n-- source\nCREATE FUNCTION 界.ÉCLAIR()\n")
        self.send(ENTER,"Definition changed")
        self.send(b"\x1b[24~","defs.sql:3")
        self.send(ENTER,"Ln 3")
        # The long basename fills the status bar. Check the bytes selected
        # by the jump through the editor's own clipboard instead.
        self.expect("Sel 6")
        self.send(COPY+END+PASTE,"ÉCLAIR()ÉCLAIR")
        self.exit(QUIT+b"\t\r")
        self.assertTrue(dest.read_text().endswith("ÉCLAIR()\n"))

    def test_unsaved_definition_supersedes_disk(self):
        p=self.home/"new.rs"
        p.write_text("fn old() {}\nnew();\n")
        self.start(p)
        self.send(SHIFT_END+b"fn new() {}"+DOWN+HOME+b"\x1b[24~","Go to Definition")
        self.expect("new.rs:1")
        self.send(ENTER,"Ln 1")
        self.exit(QUIT+b"\t\r")
        self.assertIn("fn old",p.read_text())

    def test_giant_wrapped_unicode_line(self):
        body=("abcdefghijk\t中 λ   "*120000)+"FINAL"
        self.file.write_text(body)
        self.start("--wrap","--no-journal",self.file)
        self.expect("abcdefghijk")
        self.send(CTRL_END, "FINAL")
        self.send(b"xy"+SAVE,"Saved")
        self.assertEqual(self.file.read_text(),body+"xy")
        self.send(b"\x1b[1;5H","Col 1 ")
        self.expect("abcdefghijk")
        self.exit()

    def test_journal_lock_lifecycle(self):
        self.file.write_text("original\n")
        s=self.start(self.file)
        self.send(b"one","oneoriginal")
        journal=self.home/".cache/cmedit-rs/journal"
        self.assertEqual(len(list(journal.glob("*.lock"))),1)
        other=Session(str(self.home),[self.file.name])
        self.addCleanup(other.close)
        self.assertTrue(other.wait_screen("original",2))
        other.send(b"two")
        self.assertTrue(other.wait_screen("twooriginal",2))
        self.assertEqual(len(list(journal.glob("*.lock"))),2)
        other.send(QUIT+b"\t\r")
        self.assertTrue(other.wait_exit())
        self.assertEqual(len(list(journal.glob("*.lock"))),1)
        os.kill(s.pid,signal.SIGTERM)
        self.assertTrue(s.wait_exit())
        self.assertFalse(list(journal.glob("*.lock")))
        self.assertEqual(len(list(journal.glob("*.cmj"))),1)
        for i in range(600):
            (journal/f"stale-{i}.lock").touch()
        self.start(self.file)
        self.expect("Unsaved Changes Recovered")
        self.send(ENTER,"oneoriginal")
        self.exit(SAVE+QUIT)
        self.assertFalse(list(journal.glob("*.cmj")))
        self.assertEqual(self.file.read_text(),"oneoriginal\n")

    def test_snapshot_path_cannot_delete_through_link(self):
        self.file.write_text("actual\n")
        snaps=self.home/".cache/cmedit-rs/snapshots"
        snaps.mkdir(parents=True)
        unrelated=self.home/"unrelated"
        unrelated.mkdir()
        canary=unrelated/"note.cmj"
        canary.write_text("preserve")
        (snaps/"no-folder").symlink_to(unrelated,target_is_directory=True)
        self.start(self.file)
        self.exit()
        self.assertEqual(canary.read_text(),"preserve")

    def test_mixed_document_save_and_restore(self):
        sheet=self.home/"items.csv"
        self.file.write_bytes(b"\xef\xbb\xbfTesting the editor\r\nsecond line\r\n")
        sheet.write_text("Name,Qty\nPencil,12\n")
        self.start("--line-numbers",self.file.name,sheet.name,rows=40,cols=120)
        self.expect("Testing the editor")
        self.send(END+" — 完了".encode()+SAVE,"Saved")
        self.send(b"\x1b.","Cell A1")
        self.send(DOWN+b"\x1b[C17"+SAVE,"Saved")
        self.exit()
        self.assertEqual(self.file.read_bytes(),
                         b"\xef\xbb\xbfTesting the editor"+" — 完了".encode()+b"\r\nsecond line\r\n")
        self.assertEqual(sheet.read_text(),"Name,Qty\nPencil,17\n")
        # A restored table has a table-specific hint bar.
        self.s=Session(str(self.home),["--restore"],40,120)
        self.addCleanup(self.s.close)
        self.expect("Pencil")
        self.expect("17")
        self.send(b"\x1b,","Testing the editor — 完了")
        self.exit()
        self.assertFalse(list((self.home/".cache/cmedit-rs/journal").glob("*.cmj")))

    def test_exit_drains_the_terminal_after_reaping(self):
        s=self.start()
        s.send(QUIT)
        # Deliberately let the process exit before reading its last frame.
        deadline=time.monotonic()+2
        while not s.reap() and time.monotonic()<deadline:
            time.sleep(0.005)
        self.assertTrue(s.reaped)
        self.assertEqual(s.status,0)
        self.assertTrue(s.wait_exit())
        self.assertIn(b"\x1b[?1049l",s.received)
        self.assertIn(b"\x1b[?2004l",s.received)
        self.assertTrue(termios.tcgetattr(s.fd)[3] & termios.ECHO)

    def test_signal_restores_terminal(self):
        s=self.start()
        os.kill(s.pid, signal.SIGTERM)
        self.assertTrue(s.wait_exit(2))
        self.assertIn(b"\x1b[?1049l", s.received)
        self.assertTrue(termios.tcgetattr(s.fd)[3] & termios.ECHO)

    def test_resize_wakes_idle_terminal_without_consuming_split_reports(self):
        self.file.write_bytes(b"alpha beta")
        s=self.start(self.file)
        def resize(rows,cols):
            s.screen=Screen(rows,cols)
            fcntl.ioctl(s.fd,termios.TIOCSWINSZ,
                        struct.pack("HHHH",rows,cols,cols*8,rows*16))

        # A signal (including one delivered on a worker thread) wakes
        # the loop but is neither a key nor a packet deadline.
        s.send(b"\x1b[<0;4;")
        s.pump(.03)
        resize(17,94)
        self.assertTrue(s.until(lambda:s.screen.has("alpha beta") and
                                "Quit" in "".join(s.screen.grid[-1]),.8),s.screen.text())
        self.assertFalse(termios.tcgetattr(s.fd)[3] &
                         (termios.ECHO|termios.ICANON|termios.ISIG))
        self.send(b"2M"+mouse(3,1,0,False)+b"!","alp!ha beta")
        s.send(b"\x1b[1;")
        s.pump(.03)
        resize(22,91)
        s.pump(.04)
        self.send(b"1F?","alp!ha beta?")
        # Bursts can coalesce. The eventual frame must use the latest
        # size, and unchanged dimensions should produce no extra frame.
        for i in range(64):
            resize(19+i%4,88+i%9)
        resize(24,104)
        self.assertTrue(s.until(lambda:"Quit" in "".join(s.screen.grid[-1]),3),s.screen.text())
        s.pump(.1)
        start=len(s.received)
        for _ in range(24):
            os.kill(s.pid,signal.SIGWINCH)
        s.pump(.10)
        self.assertNotIn(b"\x1b[?2026h",s.received[start:])
        self.send(SAVE,"Saved")
        self.exit()
        self.assertEqual(self.file.read_bytes(),b"alp!ha beta?")
        self.assertTrue(termios.tcgetattr(s.fd)[3]&termios.ECHO)

    def test_split_mouse_reports_never_become_saved_text(self):
        self.file.write_bytes(b"untouched")
        s = self.start(self.file)
        self.expect("untouched")
        # A stall longer than the bare Escape delay used to turn the
        # tail of each report into ordinary typing even in raw mode.
        for intro, tail in ((b"\x1b[M", b"CF-"), (b"\x1b[<35;", b"28;18M"),
                            (b"\x1b[", b"<35;32;4M")):
            s.send(intro)
            s.pump(.08)
            self.assertFalse(termios.tcgetattr(s.fd)[3] &
                             (termios.ECHO | termios.ICANON | termios.ISIG))
            s.send(tail)
            s.pump(.04)
        # An interrupted report is followed by a fresh ESC, which
        # must still introduce the next packet. Test both encodings.
        s.send(b"\x1b[<35;1;" + mouse(32, 4, 35) + b"\x1b[MC" + mouse(32, 5, 35))
        s.send(b"\x1b[<35;" + b"1" * 120 + b";32M")
        # A real, delayed click should still position the caret.
        s.send(b"\x1b[<0;")
        s.pump(.08)
        self.send(b"4;2M" + mouse(3, 1, 0, False) + b"!" + SAVE, "Saved")
        self.exit()
        self.assertEqual(self.file.read_bytes(), b"unt!ouched")
        self.assertTrue(termios.tcgetattr(s.fd)[3] & termios.ECHO)

    def test_interrupted_transfer_keeps_the_arrow_and_following_edit(self):
        self.file.write_bytes(b"one\ntwo")
        s = self.start(self.file)
        self.send(DOWN, "Ln 2")
        # The trailing ESC could start ST or a key in the next read.
        s.send(b"\x1b]5113;ac=status\x1b")
        s.pump(.02)
        self.send(b"[A\x1b]52;c;aGk=\x07!" + SAVE, "Saved")
        self.exit()
        self.assertEqual(self.file.read_bytes(), b"!one\ntwo")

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

    def test_restore_confirms_only_the_version_that_was_offered(self):
        self.file.write_text("session text\n")
        self.start(self.file)
        self.exit()
        self.file.write_text("disk text\n")
        self.s = Session(str(self.home), ["--restore"], 30, 110)
        self.addCleanup(self.s.close)
        self.expect("As You Left Them")
        self.send(b"\t\r", "session text")
        self.assertEqual(self.file.read_text(), "disk text\n")
        self.file.write_text("external change after choosing the session\n")
        self.send(SAVE, "Confirm Overwrite")
        self.assertEqual(self.file.read_text(), "external change after choosing the session\n")
        self.send(ESC)
        self.assertTrue(self.s.until(lambda: not self.s.screen.has("Confirm Overwrite"), 2))
        self.send(QUIT, "Unsaved Changes")
        self.exit(b"\t\r")
        self.assertEqual(self.file.read_text(), "external change after choosing the session\n")

    def test_recovered_draft_requires_a_decision_before_replacing_newer_disk_bytes(self):
        self.file.write_text("old\n")
        s = self.start(self.file)
        self.send(b"draft ", "draft old")
        os.kill(s.pid, signal.SIGTERM)
        self.assertTrue(s.wait_exit())
        self.file.write_text("newer disk version\n")
        self.start(self.file)
        self.expect("changed on disk")
        self.send(ENTER, "draft old")
        self.send(SAVE, "Confirm Overwrite")
        self.assertEqual(self.file.read_text(), "newer disk version\n")
        self.send(ESC)
        self.assertTrue(self.s.until(lambda: not self.s.screen.has("Confirm Overwrite"),2))
        self.send(QUIT, "Unsaved Changes")
        self.exit(b"\t\r")
        self.assertEqual(self.file.read_text(), "newer disk version\n")

    def test_live_stats_and_status_clicks(self):
        cfg = self.home/".config/cmedit-rs"
        cfg.mkdir(parents=True, exist_ok=True)
        (cfg/"config").write_text("debug-stats = on\n")
        self.start(self.file)
        self.expect("ms ")
        self.assertRegex(self.s.screen.text(), r"f [\d.]+/\d+ms (?:\d+MB )?j\d+")
        y, row = next((i, row) for i, row in enumerate(self.s.screen.text().splitlines()) if "Ln 1," in row)
        self.send(click(row.index("Ln 1,"), y), "Go to Line")
        self.send(ESC)
        self.assertTrue(self.s.until(lambda: not self.s.screen.has("Go to Line"),2))
        self.exit()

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

    def test_mouse_selection_context_menu_and_clipboard(self):
        self.file.write_text("alpha beta\nnext")
        s=self.start(self.file)
        self.send(mouse(0,1)+mouse(5,1,32)+mouse(5,1,0,False), "Sel 5")
        self.send(click(2,1,2),"Ctrl+X")
        line=next((i,row) for i,row in enumerate(s.screen.text().splitlines()) if "Ctrl+X" in row)
        self.send(click(line[1].index("Cut"),line[0]), "Cut")
        self.assertTrue(s.until(lambda: "alpha" not in s.screen.text(),2))
        self.send(PASTE,"alpha beta")
        self.exit()

    def test_menu_and_dialog_click(self):
        self.file.write_text("first\nsecond\nthird")
        s=self.start(self.file)
        self.send(click(3,0), "Close File")
        self.assertNotIn("Save All", s.screen.text())
        self.assertNotIn("Revert", s.screen.text())
        self.send(b"x")
        self.assertTrue(s.wait_exit(2))

    def test_file_menu_rechecks_revert_and_hides_open_recents(self):
        cfg = self.home / ".config/cmedit-rs/config"
        cfg.parent.mkdir(parents=True)
        cfg.write_text("auto-reload = off\n")
        self.file.write_text("original")
        s = self.start(self.file)
        self.send(b"\x1bf", "Close File")
        self.assertNotIn("Revert", s.screen.text())
        self.assertNotIn("1 " + str(self.file), s.screen.text())
        self.send(ESC)
        self.assertTrue(s.until(lambda: not s.screen.has("Close File"), 2))
        self.file.write_text("external change")
        # Send the mnemonic before the driver's next periodic file check.
        self.send(b"\x1bfv", "external change")
        self.send(b"\x1bf", "Close File")
        self.assertNotIn("Revert", s.screen.text())
        self.send(ESC)
        s.pump(.06)
        self.send(b"x\x1bf", "Revert")
        self.send(b"v", "Discard unsaved changes")
        self.send(ENTER)
        self.assertTrue(s.until(lambda: not s.screen.has("Discard unsaved changes"), 2))
        self.exit()
        self.assertEqual(self.file.read_text(), "external change")

    def test_geometry_and_status_click(self):
        self.file.write_text("a界\tbcd\nsecond")
        s=self.start("--line-numbers",self.file)
        self.send(click(8,1), "Ln 1, Col 4")
        self.send(click(99-1,22), "CRLF")
        self.send(b"\x07", "Go to Line")
        self.send(b"2")
        rows=s.screen.text().splitlines()
        y=next(i for i,row in enumerate(rows) if "Cancel" in row)
        self.send(click(rows[y].index("Go"),y), "Ln 2, Col 1")
        self.send(SAVE, "Saved")
        self.exit()
        self.assertEqual(self.file.read_bytes(),"a界\tbcd\r\nsecond".encode())

    def test_about_animation_settles_and_dismisses(self):
        s = self.start()
        self.send(b"\x1bha", "About CMeDit")
        self.expect("CMeDit Rust")
        self.assertTrue(s.until(lambda: "✦".encode() in s.received, 8), s.screen.text())
        self.expect("██ █ ██")
        s.pump(1.35)
        self.assertNotIn("✦", s.screen.text())
        mark = len(s.received)
        s.pump(.2)
        self.assertNotIn("█".encode(), s.received[mark:])
        self.send(click(1, 1) + b"typing", "typing")
        self.assertNotIn("About CMeDit", s.screen.text())
        self.exit(UNDO + QUIT)

    def test_keyboard_card_and_manual_document(self):
        self.file.write_text("original document\n")
        self.s = s = Session(str(self.home), [str(self.file)], 20, 64)
        self.addCleanup(s.close)
        self.expect("original document")
        self.send(b"\x1bOP", "Keyboard Help")
        self.expect("Ctrl+Space")
        self.send(END, "Next / previous file")
        lines = s.screen.text().splitlines()
        row = next(i for i, text in enumerate(lines) if "Manual" in text)
        self.send(click(lines[row].index("Manual"), row), "The CMeDit Manual")
        self.send(b"bad" + SAVE, "read-only")
        self.send(b"\x06terminal-key =\r", "terminal-key =")
        self.send(b"\x1b1", "original document")
        self.send(b"\x1bhm", "terminal-key =")
        self.send(b"\x1b[115;6u", "Save As")
        self.expect("Manual.md")
        target = self.home / "guide.md"
        self.send(b"guide.md\r", "[2/2] guide.md")
        self.assertEqual(target.read_bytes(), (Path(__file__).resolve().parents[1] / "docs/manual.md").read_bytes())
        self.send(b"\x1bOP\t\r", "The CMeDit Manual")
        self.send(b"\x17\x17", "original document")
        self.exit()
        self.assertEqual(self.file.read_text(), "original document\n")

    def test_menu_shortcuts_and_bookmarks(self):
        self.file.write_text("one\ntwo\nthree")
        self.start(self.file)
        self.send(b"\x1bvl", "  1 one")
        self.send(b"\x1bOQ", "Bookmark added")
        self.send(DOWN+DOWN+b"\x1b[1;2Q", "Bookmark at line 1")
        self.send(b"\x1bOP", "Keyboard Help")
        self.exit(ENTER+QUIT)

    def test_file_picker_command_palette_and_navigation(self):
        self.file.write_text("active file")
        folder=self.home/"sources"
        folder.mkdir()
        (folder/"Editor.rs").write_text("fn main() {}")
        (self.home/"target").mkdir()
        (self.home/"target"/"Editor.rs").write_text("ignored file")
        s=self.start(self.file)
        self.send(b"\x10edi","sources/Editor.rs")
        self.assertNotIn("target/Editor.rs",s.screen.text())
        self.send(ENTER,"fn main() {}")
        self.send(b"\x1b[1;3D","[1/2] note.txt")
        self.send(b"\x1b[1;3C","[2/2] Editor.rs")
        self.send(b"\x10>line numbers","View: Line Numbers")
        self.send(ENTER,"  1 fn main() {}")
        self.send(b"\x1b[9;5u","Switch Documents")
        self.send(b"note\r","[1/2] note.txt")
        self.exit()

    def test_picker_stream_order_highlights_and_switch_cycle(self):
        for name in ["alpha.txt","beta.txt","gamma.txt","delta.txt","界File.rs"]:
            (self.home/name).write_text("editing "+name)
        s=self.start("--theme","dark","alpha.txt","beta.txt","gamma.txt","delta.txt")
        self.expect("[1/4] alpha.txt")
        self.send(b"\x1b2","[2/4] beta.txt")
        self.send(b"\x1b1","[1/4] alpha.txt")
        self.send(b"\x1b[9;5u","Switch Documents")
        self.expect("3 documents")
        self.send(b"\x1b[9;5u\r","[4/4] delta.txt")
        self.send(b"\x1b0","[1/4] alpha.txt")
        start=len(s.received)
        self.send(b"\x10"+"界f".encode(),"界File.rs")
        self.assertTrue(s.until(lambda:b"\x1b[0;1;4;97;44m"+"界F".encode() in s.received[start:],2))
        self.send(ENTER,"editing 界File.rs")
        self.exit()

    def test_complete_narrow_and_comment(self):
        path=self.home/"script.py"
        path.write_text("banana band bandit\nba")
        self.start(path)
        self.send(CTRL_END+b"\0","bandit")
        self.send(b"nd\t\x1f","# bandit")
        self.send(SAVE,"Saved")
        self.exit()
        self.assertEqual(path.read_text(),"banana band bandit\n# bandit")

    def test_completion_mouse_scroll_and_repeat(self):
        original="ba0 ba1 ba2 ba3 ba4 ba5 ba6 ba7 ba8 ba9 ba10 ba11\n界 ba\n"
        self.file.write_text(original)
        s=self.start(self.file)
        self.send(CTRL_END+b"\0")
        def popup(word):
            return next(((i,row.index(word)) for i,row in enumerate(s.screen.text().split("\n"))
                         if i>2 and word in row),None)
        self.assertTrue(s.until(lambda:popup("ba0"),2),s.screen.text())
        y,x=popup("ba0")
        self.assertEqual((x,y),(4,3))
        self.send(mouse(x,y,65))
        self.assertTrue(s.until(lambda:popup("ba3")== (y,x),2),s.screen.text())
        self.send(click(x,y+1),"界 ba4")
        self.send(UNDO+b"\0\0\t","界 ba1")
        self.send(SAVE,"Saved")
        self.exit()
        self.assertEqual(self.file.read_text(),original.replace("界 ba\n","界 ba1\n"))

    def test_explorer_tree_and_create(self):
        folder=self.home/"ws"
        sub=folder/"lib"
        sub.mkdir(parents=True)
        (sub/"file.txt").write_bytes(b"inside")
        (folder/"aaa.txt").write_bytes(b"outside")
        s=self.start(folder)
        self.expect("lib/")
        self.send(b"\x1b[C","file.txt")
        self.send(DOWN+ENTER,"inside")
        self.send(b"\x02\x1b[2~","New File or Folder")
        self.send(b"created.txt\r","created.txt")
        self.assertTrue(s.until(lambda:(sub/"created.txt").is_file(),2))
        self.send(b"\x1bOQ","Rename")
        # F2 starts at the end of the name. Appending and replacing the
        # whole name are distinct operations in the explorer.
        self.send(b"2\r","created.txt2")
        self.assertTrue(s.until(lambda:(sub/"created.txt2").is_file(),2))
        self.assertFalse((sub/"created.txt").exists())
        self.send(b"\x1bOQ","Rename")
        self.send(ALL+b"other.txt\r","other.txt")
        self.assertTrue(s.until(lambda:(sub/"other.txt").is_file(),2))
        self.assertFalse((sub/"created.txt2").exists())
        self.send(b"\x1b[3~","cannot be undone")
        self.send(ENTER)
        self.assertTrue(s.until(lambda: "cannot be undone" not in s.screen.text(),2))
        self.assertTrue((sub/"other.txt").is_file())
        self.exit()

    def test_modal_browser(self):
        self.file.write_text("opened through browser")
        self.start()
        self.send(b"\x0f","Open File")
        self.send(DOWN+ENTER,"opened through browser")
        self.exit()

    def start_table(self,contents,readonly=False):
        path=self.home/"data.csv"
        path.write_bytes(contents)
        args=(["--readonly"] if readonly else [])+[str(path)]
        self.s=s=Session(str(self.home),args,24,110)
        self.addCleanup(s.close)
        self.expect("Cell A1")
        return path

    def test_csv_live_save_undo_toggle_and_sort(self):
        path=self.start_table(b"name,age\nSam,23\nBen,9\n")
        self.send(DOWN+b"Jane"+SAVE,"Saved")
        self.assertEqual(path.read_bytes(),b"name,age\nJane,23\nBen,9\n")
        self.send(ENTER+b"\x1b[C\x1bs","Sorted by B ascending")
        self.send(UNDO+b"\x1bt","Jane,23")
        self.send(b"\x1bt","TABLE")
        self.exit()

    def test_csv_multiline_quotes_and_find(self):
        path=self.start_table(b'name,age\r\n"ab,cd",5\r\n')
        self.send(b"\x06cd\r","Match 1 of 1 in A2")
        self.send(ENTER+b"\x1b[13;2u"+b'next"'+ENTER+SAVE,"Saved")
        self.exit()
        self.assertEqual(path.read_bytes(),b'name,age\r\n"ab,cd\r\nnext""",5\r\n')

    def test_csv_restoring_saved_values_keeps_quotes_and_drops_dirty_prompt(self):
        original = b'"heading","notes"\r\n"A","one\r\ntwo"\r\n"B",""\r\n'
        path = self.start_table(original)
        self.send(DOWN + DOWN + b"X\tY\t", "Cell B3")
        self.send(HOME + b"B\t\x1b[3~" + SAVE, "Saved")
        self.assertEqual(path.read_bytes(), original)
        # Repeat without saving. Restoring the values should be clean,
        # so a single Ctrl+Q exits without a confirmation dialog.
        self.send(HOME + b"X\t" + HOME + b"B\t")
        self.exit()
        self.assertEqual(path.read_bytes(), original)

    def test_csv_rejected_sparse_cut_leaves_the_document_clean(self):
        original = b"," * 4095 + b"\n" + b"x\n" * 3000
        path = self.start_table(original)
        self.send(ALL + CUT, "Selection exceeds table limits")
        self.exit()
        self.assertEqual(path.read_bytes(), original)

    def test_csv_pan_and_drag_both_scrollbars_across_other_regions(self):
        def row(key):
            return ",".join([key] + ["column-%02d" % i for i in range(20)] + ["far-edge"])
        original = ("\n".join([row("first")] + [row(f"r{i:03d}") for i in range(1, 100)]) + "\n").encode()
        path = self.start_table(original)
        self.assertFalse(self.s.screen.has("far-edge"))
        self.send(mouse(7,21) + mouse(108,0,32) + mouse(108,0,0,False), "far-edge")
        self.expect("Cell A1")
        self.send(HOME, "first")
        self.send(mouse(109,1) + mouse(0,23,32) + mouse(0,23,0,False), "r099")
        self.expect("first")  # frozen header
        self.send(mouse(109,20) + mouse(0,0,32) + mouse(0,0,0,False), "r001")
        self.exit()
        self.assertEqual(path.read_bytes(), original)

    def test_csv_cell_find_typed_sort_and_resize(self):
        path = self.start_table(b'price,description\n$100,"one\ntwo\nthree\nfour\nfive\nsix"\n$9,Paris\n$50,Paris Paris\n')
        s = self.s
        self.send(b"\x06Paris", "2 matching cells")
        self.send(ENTER, "Match 1 of 2 in B3")
        self.send(b"\x1bOR", "Match 2 of 2 in B4")
        self.send(b"\x1b[1;5H\x1b[?62;22c", "Cell A1")
        self.send(mouse(1,5,35))
        self.assertTrue(s.until(lambda: b"]22;row-resize" in s.received, 2),s.screen.text())
        self.send(mouse(1,5) + mouse(1,7,32) + mouse(1,7,0,False), "five")
        self.expect("Row 2 height: 5 of 6 lines")
        self.send(mouse(8,1)+mouse(14,1,32)+mouse(14,1,0,False),"Column A width: 11")
        self.send(b"\x1bs", "Sorted by A ascending")
        self.expect("five")
        self.send(SAVE, "Saved")
        self.exit()
        self.assertEqual(path.read_bytes(), b'price,description\n$9,Paris\n$50,Paris Paris\n$100,"one\ntwo\nthree\nfour\nfive\nsix"\n')

    def test_clickable_table_and_search_hints(self):
        path = self.start_table(b"a,b\none,two\n")
        s = self.s
        def press(label, expected):
            hint = s.screen.text().splitlines()[-1]
            self.assertIn(label, hint)
            self.send(click(hint.index(label) + len(label) - 1, 23), expected)
        press("Tab Next", "Cell B1")
        press("Enter Edit", "Enter Commit")
        self.send(b"X", "bX")
        press("Esc Cancel", "Enter Edit")
        self.send(DOWN, "Cell B2")
        press("Enter Edit", "Enter Commit")
        self.send(b"Z", "woZ")  # leave the last cell free for the insertion cursor
        press("Enter Commit", "Enter Edit")
        self.expect("twoZ")
        press("^S Save", "Saved")
        self.assertEqual(path.read_bytes(), b"a,b\none,twoZ\n")
        press("A+T Text", "one,twoZ")
        self.send(b"\x1bOS", "Search/Open")
        press("A+H Replace", "[Replace All]")
        press("Esc Editor", "one,twoZ")
        self.exit()

    def test_csv_readonly(self):
        path=self.start_table(b"name,age\nBen,23",True)
        self.send(DOWN+b"X"+ENTER+b"\x1bs"+CUT+SAVE,"read-only")
        self.exit()
        self.assertEqual(path.read_bytes(),b"name,age\nBen,23")

    def test_workspace_limits_open_buffers_and_staging_to_active_root(self):
        project=self.home/"project"
        other=self.home/"project-old"
        for d in (project, other, project/"target", project/"Temp"):
            d.mkdir()
        selected=project/"edit.txt"
        sibling=other/"unrelated.txt"
        ignored=project/"target"/"generated.txt"
        for p in [selected,sibling,ignored,project/"Temp"/"scratch.txt",project/"icon.ico"]:
            p.write_text("needle in "+p.name+"\n")
        self.start(selected,sibling,ignored)
        self.expect("[1/3] edit.txt")
        self.send(b"\x1bOSneedle\t\tTEMP\r","1 result in 1 file")
        self.expect("needle in edit.txt")
        for name in ["unrelated.txt","generated.txt","scratch.txt","icon.ico"]:
            self.assertFalse(self.s.screen.has(name))
        self.send(b"\x1b[17~gold\x1br","Replaced 1 occurrences")
        self.expect("gold in edit.txt")
        self.send(SAVE,"Saved")
        self.send(b"\x1b2","needle in unrelated.txt")
        self.send(b"\x1b3","needle in generated.txt")
        self.exit()
        self.assertEqual(selected.read_text(),"gold in edit.txt\n")
        for p in [sibling,ignored,project/"Temp"/"scratch.txt",project/"icon.ico"]:
            self.assertEqual(p.read_text(),"needle in "+p.name+"\n")

    def test_workspace_globs_root_restore_and_stale_replacement(self):
        project=self.home/"project"
        project.mkdir()
        nested=project/"src"
        nested.mkdir()
        top=project/"entry.txt"
        top.write_text("search starting here\n")
        hit=nested/"FoO.PY"
        hit.write_text("needle in selected\n")
        (nested/"generated.py").write_text("needle in ignored\n")
        (project/"different.py").write_text("needle at root\n")
        self.start(top)
        self.send(b"\x1bOSneedle\t/src/***/?oo.py,!**/generated.py\r","1 result in 1 file")
        self.expect("src/FoO.PY")
        self.send(DOWN+DOWN+ENTER,"needle in selected")
        self.send(b"\x1b[18~","src/FoO.PY")
        self.expect("1 result in 1 file")
        self.send(b"\x1b[17~changed\x1br","fresh search")
        self.send(ESC,"Quit")
        self.exit()
        self.assertEqual(hit.read_text(),"needle in selected\n")

    def test_workspace_regex_replacement_interrupts_a_long_match(self):
        self.file.write_text("needle in open text\n")
        large = self.home/"many.txt"
        large.write_bytes(b"a"*990_000 + b"\n")
        s = self.start(self.file)
        # A wide repeated group leaves hundreds of active threads on
        # every 'a'. The replacement request must interrupt inside the line.
        self.send(b"\x1bOS(?:a{512})+b\x1bx", "Searching")
        self.send(b"\x1bOSnee+dle\r", "1 result in 1 file")
        self.expect("needle in open text")
        self.send(b"\x1bOS^\r", "0 results in 0 files")
        self.send(b"\x1bOS(a+\r", "Missing )")
        self.send(b"\x1bOS[0-Z]+ <never>\r", "0 results in 0 files")
        self.assertFalse(s.screen.has("Searching"))
        self.exit()

    def test_large_replacement_confirms_writes_and_leaves_open_tabs_unsaved(self):
        # The 51st file changes the save contract. Exercise cancellation
        # and confirmation with the same open buffer and 50 closed files.
        self.file.write_bytes(b"needle in editor\n")
        closed = [self.home / f"closed-{i}.txt" for i in range(50)]
        before = b"needle on disk\r\n"
        for path in closed:
            path.write_bytes(before)
        self.start(self.file, cols=120)
        self.send(b"\x1bOSneedle\r", "51 results in 51 files")
        self.send(b"\x1b[17~updated\x1br", "Write to Disk")
        self.expect("50 closed files")
        self.send(ESC)
        self.assertTrue(self.s.until(lambda: not self.s.screen.has("Write to Disk"), 2))
        self.assertTrue(all(p.read_bytes() == before for p in closed))
        self.send(b"\x1br", "Write to Disk")
        self.send(ENTER, "Saved 50 files")
        self.expect("updated in editor")
        self.assertEqual(self.file.read_bytes(), b"needle in editor\n")
        self.assertTrue(all(p.read_bytes() == b"updated on disk\r\n" for p in closed))
        self.send(UNDO, "needle in editor")
        self.exit()

    def test_unverified_picture_never_saves_over_the_original(self):
        source = Path(__file__).resolve().parents[1] / "tests/fixtures/images/rgb.png"
        path = self.home / "unverified.png"
        original = source.read_bytes()
        path.write_bytes(original)
        self.file.write_text("switching documents\n")
        self.start(path, self.file, cols=128)
        self.expect("Unverified PNG")
        self.expect("[1/2] unverified.png")
        self.send(b"\x1b.", "switching documents")
        self.assertFalse(self.s.screen.has("Unverified PNG"))
        self.send(b"\x1b,", "Unverified PNG")
        self.send(b"\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t", "pixels")
        self.send(b"e", "drag to draw")
        self.send(SAVE, "Save Picture As")
        self.expect("Save a copy")
        self.send(ALL + b"./unverified.png" + ENTER, "Cannot replace the source")
        self.assertEqual(path.read_bytes(), original)
        self.send(ESC)
        self.assertTrue(self.s.until(lambda: not self.s.screen.has("Save failed"), 2))
        self.send(SAVE, "Save Picture As")
        self.send(ALL + b"checked-copy.png" + ENTER, "Saved checked-copy.png")
        self.exit()
        self.assertEqual(path.read_bytes(), original)
        copy = self.home / "checked-copy.png"
        self.assertTrue(copy.read_bytes().startswith(b"\x89PNG"))
        self.assertNotEqual(copy.read_bytes(), original)

    def test_workspace_regex_stages_without_writing(self):
        self.file.write_text("X12 abc\n")
        other=self.home/"other.txt"
        other.write_text("X34 z\n")
        self.start(self.file)
        self.send(b"\x1bOSX(\\d+)\x1bx","2 results in 2 files")
        self.send(b"\x1b[17~ID-$1\x1br","Replaced 2 occurrences")
        self.expect("ID-12 abc")
        self.assertEqual(self.file.read_text(),"X12 abc\n")
        self.assertEqual(other.read_text(),"X34 z\n")
        self.send(b"\x1b2","ID-34 z")
        self.send(b"\x10>save all\r","Save 2 files")
        self.send(ENTER,"Saved 2 files")
        self.exit()
        self.assertEqual(self.file.read_text(),"ID-12 abc\n")
        self.assertEqual(other.read_text(),"ID-34 z\n")

    def test_readonly_and_controls(self):
        self.file.write_bytes(b"a\x1b[2Jb\x01")
        s=self.start("--readonly",self.file)
        self.expect("a^[[2Jb^A")
        self.send(ALL+b"x"+CUT+SAVE,"read-only")
        self.exit()
        self.assertEqual(self.file.read_bytes(),b"a\x1b[2Jb\x01")
        self.assertNotIn(b"a\x1b[2Jb",s.received)

    def test_negotiated_repeat_scroll_links_and_click(self):
        url="https://example.test/café"
        self.file.write_text("See "+url+".\n"+"".join(
            f"row-{i:03d} {chr(65+i%26)*64}\n" for i in range(100)))
        helper=self.home/"xdg-open"
        helper.write_text("#!/bin/sh\nprintf '%s' \"$1\" > clicked\n")
        helper.chmod(0o700)
        self.s=s=Session(str(self.home),[str(self.file)],24,100,
                         extra_env={"PATH":str(self.home)+":/usr/bin:/bin"})
        self.addCleanup(s.close)
        self.expect("row-001 "+"B"*64)
        self.assertIn(b"\x1b[2b\x1b[?6n",s.received)
        self.assertNotIn(b"\x1b[63b",s.received)
        self.assertIn(b";https://example.test/caf%C3%A9\x1b\\",s.received)
        self.send(click(16,1,16))
        self.assertTrue(s.until(lambda: (self.home/"clicked").exists() and (self.home/"clicked").stat().st_size>0,3))
        self.assertEqual((self.home/"clicked").read_text(),"https://example.test/caf%C3%A9")
        # Positive DECXCPR and DA1 replies followed by a scroll.
        mark=len(s.received)
        self.send(b"\x1b[?1;5;1R\x1b[?62;22c"+mouse(13,3,65))
        self.assertTrue(s.until(lambda:b"\x1b[3S" in s.received[mark:],3),s.screen.text())
        self.assertIn(b"\x1b[63b",s.received[mark:])
        self.assertIn("row-002 "+"C"*64,"".join(s.screen.grid[1]))
        self.send(mouse(13,3,64),"See "+url+".")
        self.assertIn(b"\x1b[3T",s.received[mark:])
        self.exit()

    def test_pixel_mode_fence_and_double_click_use_terminal_cells(self):
        self.file.write_bytes(b"alpha beta gamma")
        s = self.start("--text-render=kitty", self.file, rows=24, cols=80)
        self.send(b'\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t\x1b[?1016;2$y')
        self.assertTrue(s.until(lambda: b"\x1b[?1016h\x1b[?1016$p" in s.received, 4))
        # A terminal can send its first pixel report before the query
        # response. It cannot be a cell when the row exceeds the grid.
        self.send(click(12 * 8, 26) + b"!")
        self.send(b"\x1b[?1016;1$y")
        # Two slightly different points in the same cell select one word.
        self.send(click(7 * 8 + 1, 21) + click(7 * 8 + 3, 22) + b"B")
        self.send(SAVE)
        self.exit()
        self.assertEqual(self.file.read_bytes(), b"alpha B g!amma")

    def test_focus_reasserts_input_modes_and_legacy_clicks_stay_in_cells(self):
        self.file.write_bytes(b"abcde")
        s = self.start("--text-render=kitty", self.file, rows=24, cols=80)

        def refocus(encoding):
            mark = len(s.received)
            self.send(b"\x1b[O\x1b[I")
            self.assertTrue(s.until(lambda: encoding in s.received[mark:], 3))
            s.pump(.1)
            tail = s.received[mark:]
            self.assertIn(b"\x1b[?2004h", tail)
            self.assertIn(b"\x1b[?1002h", tail)
            self.assertNotIn(b"\x1b[>1u", tail)  # do not push another keyboard mode
            self.assertNotIn(b"\x1b[?1004h", tail)  # no focus-report feedback loop
            self.assertEqual(tail.count(encoding), 1)

        refocus(b"\x1b[?1006h")
        self.send(b'\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t\x1b[?1016;2$y')
        self.assertTrue(s.until(lambda: b"\x1b[?1016h\x1b[?1016$p" in s.received, 4))
        self.send(b"\x1b[?1016;1$y")
        refocus(b"\x1b[?1016h\x1b[?1016$p")
        # A queued X10 packet always encodes cells (column 3, row 1).
        # Dividing those values by the pixel size would click the menu.
        self.send(b'\x1b[M $"\x1b[M#$"!' + SAVE)
        self.exit()
        self.assertEqual(self.file.read_bytes(), b"abc!de")

    def test_text_area_size_without_cell_or_ioctl_reply(self):
        s = self.start("--text-render=kitty", rows=24, cols=80, cell=(0, 0))
        self.assertIn(b"\x1b[14t", s.received)
        self.send(b"\x1b[4;481;724t")
        s.pump(.06)
        self.assertNotIn(b"\x1b_Ga=t", s.received)
        self.send(b"\x1b_Gi=31;OK\x1b\\")

        def painted(w, h, mark=0):
            pattern = rb'\x1b_Ga=t,f=32,q=2,i=235\d+,s=%d,v=%d,' % (w, h)
            self.assertTrue(s.until(lambda: re.search(pattern, s.received[mark:]), 4))

        painted(720, 20)
        mark = len(s.received)
        s.screen = Screen(29, 100)
        fcntl.ioctl(s.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 29, 100, 0, 0))
        self.assertTrue(s.until(lambda: b"\x1b[14t" in s.received[mark:], 4))
        self.send(b"\x1b[4;638;1000t")
        painted(1000, 22, mark)
        # A direct cell measurement wins even if a stale area reply
        # arrives later in the very same input batch.
        self.send(b"\x1b[6;21;11t\x1b[4;638;1000t")
        painted(1100, 21, mark)
        self.exit()

    def test_pixel_geometry_after_terminal_font_zoom(self):
        """Font zoom can change the cell, the grid, or both, with no focus-in."""
        s = self.start("--text-render=kitty", rows=24, cols=80)

        def sized(mark, cols, w, h):
            bar = rb'\x1b_Ga=t,f=32,q=2,i=235\d+,s=%d,v=%d,' % (cols * w, h)
            self.assertTrue(s.until(lambda: re.search(bar, s.received[mark:]), 5))

        def resize(rows, cols, w, h):
            s.pump(.08)
            mark = len(s.received)
            s.screen = Screen(rows, cols)
            fcntl.ioctl(s.fd, termios.TIOCSWINSZ,
                        struct.pack("HHHH", rows, cols, cols * w, rows * h))
            self.assertTrue(s.until(lambda: b'\x1b[16t' in s.received[mark:], 5))
            return mark

        self.send(b'\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t')
        sized(0, 80, 8, 16)
        # Same number of cells, different ioctl pixel geometry.
        mark = resize(24, 80, 10, 22)
        sized(mark, 80, 10, 22)
        # No ioctl pixels, like a nested PTY. The new reply must win.
        mark = resize(23, 79, 0, 0)
        self.send(b'\x1b[6;23;10t')
        sized(mark, 79, 10, 23)
        s.pump(.15)
        self.assertEqual(s.received[mark:].count(b'\x1b[16t'), 1)
        self.exit()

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
