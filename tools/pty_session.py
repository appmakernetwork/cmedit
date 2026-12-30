"""PTY harness adapted from CMeDit docs/plans/bench/pty_journal.py (GPL-3.0-only).
Runs the editor in an isolated HOME. This emulator also handles wide text.
"""
import fcntl
import os
import pty
import select
import signal
import struct
import termios
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BINARY = os.path.join(ROOT, "cmedit")

ROWS, COLS = 40, 120

# Keys, as the raw bytes a terminal would send.
CTRL_S = b"\x13"
CTRL_Q = b"\x11"
ENTER = b"\r"
TAB = b"\t"


# ---------------------------------------------------------------------------
# A very small VT emulator: enough to reconstruct what is on the screen.

class Screen:
    def __init__(self, rows, cols):
        self.rows, self.cols = rows, cols
        self.grid = [[" "] * cols for _ in range(rows)]
        self.cy = self.cx = 0
        self.top, self.bot = 0, rows - 1
        self.pending = b""
        self.last = " "

    def text(self):
        return "\n".join("".join(r).rstrip() for r in self.grid)

    def has(self, s):
        return s in self.text()

    # -- painting ----------------------------------------------------------

    def _put(self, ch):
        import unicodedata
        if unicodedata.combining(ch):
            if self.cx:
                self.grid[self.cy][self.cx - 1] += ch
            return
        if unicodedata.east_asian_width(ch) in ("W", "F") and self.cx + 1 < self.cols:
            self.grid[self.cy][self.cx] = ch
            self.cx += 1
            ch = ""
        if 0 <= self.cy < self.rows and 0 <= self.cx < self.cols:
            self.grid[self.cy][self.cx] = ch
        self.last = ch
        self.cx += 1
        if self.cx >= self.cols:
            self.cx = self.cols - 1

    def _blank_row(self):
        return [" "] * self.cols

    def _scroll_up(self, n):
        for _ in range(n):
            del self.grid[self.top]
            self.grid.insert(self.bot, self._blank_row())

    def _scroll_down(self, n):
        for _ in range(n):
            del self.grid[self.bot]
            self.grid.insert(self.top, self._blank_row())

    def _index(self):
        if self.cy == self.bot:
            self._scroll_up(1)
        else:
            self.cy = min(self.rows - 1, self.cy + 1)

    # -- parsing -----------------------------------------------------------

    def feed(self, data):
        b = self.pending + data
        i, n = 0, len(b)
        while i < n:
            c = b[i]
            if c == 0x1B:
                j = self._escape(b, i, n)
                if j is None:
                    break                      # incomplete: wait for more
                i = j
            elif c == 0x0D:
                self.cx = 0
                i += 1
            elif c == 0x0A:
                self._index()
                i += 1
            elif c == 0x08:
                self.cx = max(0, self.cx - 1)
                i += 1
            elif c == 0x09:
                self.cx = min(self.cols - 1, (self.cx // 8 + 1) * 8)
                i += 1
            elif c < 0x20 or c == 0x7F:
                i += 1
            else:
                ln = 1
                if c >= 0xF0:
                    ln = 4
                elif c >= 0xE0:
                    ln = 3
                elif c >= 0xC0:
                    ln = 2
                if i + ln > n:
                    break
                try:
                    self._put(b[i:i + ln].decode("utf-8"))
                except UnicodeDecodeError:
                    self._put("?")
                i += ln
        self.pending = b[i:]

    def _escape(self, b, i, n):
        if i + 1 >= n:
            return None
        c = b[i + 1]
        if c == 0x5B:                                   # CSI
            j = i + 2
            while j < n and not (0x40 <= b[j] <= 0x7E):
                j += 1
            if j >= n:
                return None
            self._csi(b[i + 2:j].decode("latin-1"), chr(b[j]))
            return j + 1
        if c in (0x5D, 0x50, 0x5F, 0x5E, 0x58):         # OSC / DCS / APC / PM / SOS
            j = i + 2
            while j < n:
                if b[j] == 0x07:
                    return j + 1
                if b[j] == 0x1B and j + 1 < n and b[j + 1] == 0x5C:
                    return j + 2
                if b[j] == 0x1B and j + 1 >= n:
                    return None
                j += 1
            return None
        return i + 2                                    # two-byte escape

    def _csi(self, params, final):
        private = params[:1] in ("?", ">", "<", "=")
        if private:
            params = params[1:]
        nums = []
        for p in params.split(";"):
            try:
                nums.append(int(p))
            except ValueError:
                nums.append(None)
        def arg(k, d=1):
            v = nums[k] if k < len(nums) else None
            return d if v is None else v

        if private and final not in ("J", "K"):
            return                                      # mode set/reset etc.
        if final in ("H", "f"):
            self.cy = max(0, min(self.rows - 1, arg(0) - 1))
            self.cx = max(0, min(self.cols - 1, arg(1) - 1))
        elif final == "A":
            self.cy = max(0, self.cy - arg(0))
        elif final == "B":
            self.cy = min(self.rows - 1, self.cy + arg(0))
        elif final == "C":
            self.cx = min(self.cols - 1, self.cx + arg(0))
        elif final == "D":
            self.cx = max(0, self.cx - arg(0))
        elif final == "G":
            self.cx = max(0, min(self.cols - 1, arg(0) - 1))
        elif final == "d":
            self.cy = max(0, min(self.rows - 1, arg(0) - 1))
        elif final == "J":
            mode = arg(0, 0)
            if mode == 0:
                for x in range(self.cx, self.cols):
                    self.grid[self.cy][x] = " "
                for y in range(self.cy + 1, self.rows):
                    self.grid[y] = self._blank_row()
            elif mode == 1:
                for y in range(self.cy):
                    self.grid[y] = self._blank_row()
                for x in range(self.cx + 1):
                    self.grid[self.cy][x] = " "
            else:
                self.grid = [self._blank_row() for _ in range(self.rows)]
        elif final == "K":
            mode = arg(0, 0)
            if mode == 0:
                for x in range(self.cx, self.cols):
                    self.grid[self.cy][x] = " "
            elif mode == 1:
                for x in range(self.cx + 1):
                    self.grid[self.cy][x] = " "
            else:
                self.grid[self.cy] = self._blank_row()
        elif final == "X":
            for x in range(self.cx, min(self.cols, self.cx + arg(0))):
                self.grid[self.cy][x] = " "
        elif final == "r":
            self.top = max(0, arg(0) - 1)
            self.bot = min(self.rows - 1, arg(1, self.rows) - 1)
            if self.top >= self.bot:
                self.top, self.bot = 0, self.rows - 1
            self.cy = self.cx = 0
        elif final == "S":
            self._scroll_up(arg(0))
        elif final == "T":
            self._scroll_down(arg(0))
        elif final == "L":
            for _ in range(arg(0)):
                if self.cy <= self.bot:
                    del self.grid[self.bot]
                    self.grid.insert(self.cy, self._blank_row())
        elif final == "M":
            for _ in range(arg(0)):
                if self.cy <= self.bot:
                    del self.grid[self.cy]
                    self.grid.insert(self.bot, self._blank_row())
        elif final == "P":
            for _ in range(arg(0)):
                del self.grid[self.cy][self.cx]
                self.grid[self.cy].append(" ")
        elif final == "@":
            for _ in range(arg(0)):
                self.grid[self.cy].insert(self.cx, " ")
                del self.grid[self.cy][-1]
        elif final == "b":
            ch = self.last
            for _ in range(arg(0)):
                self._put(ch)
        # m / h / l / t / n / c / q and friends: nothing to reconstruct.


# ---------------------------------------------------------------------------
# One editor process under a PTY, with a throwaway HOME.

class Session:
    def __init__(self, home, args=(), rows=ROWS, cols=COLS, extra_env=None, cell=(8, 16)):
        env = dict(os.environ)
        env["HOME"] = home
        env["XDG_CACHE_HOME"] = os.path.join(home, ".cache")
        env["XDG_CONFIG_HOME"] = os.path.join(home, ".config")
        env["XDG_DATA_HOME"] = os.path.join(home, ".local", "share")
        env["XDG_STATE_HOME"] = os.path.join(home, ".local", "state")
        env["TERM"] = "xterm-256color"
        env.pop("DISPLAY", None)
        env.pop("WAYLAND_DISPLAY", None)
        env.pop("CMEDIT_SOCKET", None)
        env.pop("XDG_RUNTIME_DIR", None)
        # Never ask the terminal running the tests for another pane.
        for name in ("TMUX", "ZELLIJ", "WEZTERM_PANE", "KITTY_WINDOW_ID",
                     "KITTY_LISTEN_ON", "WT_SESSION"):
            env.pop(name, None)
        env.update(extra_env or {})
        self.screen = Screen(rows, cols)
        self.received = bytearray()
        self.reaped = False
        self.status = None
        pid, fd = pty.fork()
        if pid == 0:
            try:
                os.chdir(home)
                os.execve(BINARY, [BINARY] + list(args), env)
            except Exception:
                pass
            os._exit(127)
        self.pid, self.fd = pid, fd
        fcntl.ioctl(fd, termios.TIOCSWINSZ,
                    struct.pack("HHHH", rows, cols, cols * cell[0], rows * cell[1]))

    # The editor writes a frame per batch; if nobody drains the PTY it blocks,
    # so every wait in this file goes through pump().
    def pump(self, secs=0.0):
        end = time.monotonic() + secs
        while True:
            r, _, _ = select.select([self.fd], [], [], 0.02)
            if r:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    data = b""
                if not data:
                    self.reap()
                    return
                self.screen.feed(data)
                self.received.extend(data)
                if time.monotonic() < end:
                    continue
            if time.monotonic() >= end:
                return

    def until(self, cond, timeout, what=""):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if cond():
                return True
            self.pump(0.05)
        return bool(cond())

    def wait_screen(self, needle, timeout=10.0):
        return self.until(lambda: self.screen.has(needle), timeout)

    def send(self, data):
        os.write(self.fd, data)

    def type(self, text, chunk=8):
        data = text.encode("utf-8")
        for i in range(0, len(data), chunk):
            self.send(data[i:i + chunk])
            self.pump(0.05)

    def reap(self):
        if self.reaped:
            return True
        try:
            pid, st = os.waitpid(self.pid, os.WNOHANG)
        except ChildProcessError:
            self.reaped = True
            return True
        if pid:
            self.reaped, self.status = True, st
            return True
        return False

    def wait_exit(self, timeout=10.0):
        end = time.monotonic() + timeout
        while not self.reap():
            if time.monotonic() >= end:
                return False
            self.pump(0.05)
        # waitpid can win the race against the final PTY read. The slave
        # has closed, but its restoration sequences may still be queued.
        # Drain until EOF, bounded in case a child retained a duplicate.
        self.pump(0.05)
        return True

    def kill(self, sig=signal.SIGKILL):
        try:
            os.kill(self.pid, sig)
        except ProcessLookupError:
            pass

    def close(self):
        if not self.reaped:
            self.kill()
            self.wait_exit(3.0)
        try:
            os.close(self.fd)
        except OSError:
            pass
