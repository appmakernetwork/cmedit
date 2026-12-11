#!/usr/bin/env python3
"""PTY verification of the terminal panel's graphics and host features.

Drives the real ./cmedit over a pseudo-terminal whose harness answers the
startup probes as a kitty, a sixel or a silent terminal, opens the panel,
and runs small Python programs in its shell that ask the panel's emulator
what a terminal would be asked and draw pictures:

  a. kitty: the outer terminal answers the kitty graphics probe (i=31) and
     the cell size (CSI 6;16;8t). In the panel a program reads DA1 (sixel
     attribute 4 is offered), a kitty query (a=q answers OK), CSI 16t
     (the cell, 16x8) and CSI 14t (the grid in pixels); a 40x32 kitty
     picture (a=T) shows as an upload (a=t) with an id in [2800000000, 3000000000) (App.termGfxFirstId..termGfxLastId)
     and a placement (a=p) of it; with the menu bar open (F10) the
     placement goes and the picture shows as half-blocks, and comes back
     on Escape; `clear` takes the placement away (a=d).
  b. sixel: the outer terminal says sixel in DA1 (no kitty). In the panel a
     40x18 sixel picture shows as a sixel the editor paints (DCS ... q),
     and the panel's DA1 offers 4; with ImageMagick installed, so does
     `magick test/data/sixel/pal.png sixel:-`.
  c. silent: no replies. The panel's DA1 has no 4, a kitty query gets no
     answer, CSI 16t still answers (the cell size comes from the ioctl)
     and a picture puts nothing on the real terminal.
  d. hints: a program's OSC 12 cursor colour reaches the real terminal
     while the panel has the keys (as rgb:ff/00/00) and the theme's comes
     back when the document takes them; its OSC 22 pointer shape is set
     when the mouse moves over the panel's grid.
  e. pixels: with the outer terminal able to switch SGR-Pixels (DECRQM
     1016 answered 2) and a program asking ?1016, the editor switches the
     real terminal to pixel reports, and a click at a pixel inside the
     grid reaches the program as pixels from the grid's own corner.

    python3 docs/plans/bench/pty_term_gfx.py [scenario...]

PTY_TERM_SHOW=1 prints the screens. Exit status is the number of failed
scenarios.
"""

import os
import re
import shutil
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_journal as pj  # noqa: E402
from pty_svg import RawSession  # noqa: E402

if os.environ.get("CMEDIT_BIN"):
    pj.BINARY = os.path.abspath(os.environ["CMEDIT_BIN"])

REPO = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".."))
WORK = os.environ.get("PTY_TERM_WORK") or os.path.expanduser("~/.cache/cmedit-work")
ROWS, COLS = 30, 100
PROMPT = "hub$ "
TOGGLE = b"\x1b[96;5u"
CTRL_Q = b"\x11"
SHOW = bool(os.environ.get("PTY_TERM_SHOW"))

KITTY_REPLY = b"\x1b_Gi=31;OK\x1b\\" + b"\x1b[6;16;8t" + b"\x1b[?62;22c"
SIXEL_REPLY = b"\x1b[6;16;8t" + b"\x1b[?62;4;22c"

PROBE = r'''
import os, sys, termios, tty, select, time
fd = sys.stdin.fileno()
old = termios.tcgetattr(fd)
tty.setraw(fd)
def ask(q, done, timeout=1.5):
    os.write(1, q)
    buf = b""
    end = time.time() + timeout
    while time.time() < end:
        r, _, _ = select.select([fd], [], [], 0.05)
        if r:
            buf += os.read(fd, 4096)
            if done(buf):
                break
    return buf
res = []
res.append(("da1", ask(b"\x1b[c", lambda b: b.endswith(b"c"))))
res.append(("kq", ask(b"\x1b_Gi=7,a=q,s=1,v=1,f=24;AAAA\x1b\\", lambda b: b.endswith(b"\x1b\\"))))
res.append(("t16", ask(b"\x1b[16t", lambda b: b.endswith(b"t"))))
res.append(("t14", ask(b"\x1b[14t", lambda b: b.endswith(b"t"))))
res.append(("t18", ask(b"\x1b[18t", lambda b: b.endswith(b"t"))))
termios.tcsetattr(fd, termios.TCSADRAIN, old)
for k, v in res:
    print("R_%s=%s" % (k, v.decode("latin-1").replace("\x1b", "^")))
'''

KITTY_IMG = r'''
import base64, os, sys
w, h = 40, 32
px = bytes([255, 0, 0, 255]) * (w * h)
b = base64.b64encode(px)
chunks = [b[i:i + 4096] for i in range(0, len(b), 4096)]
out = b""
for i, c in enumerate(chunks):
    head = b"a=T,f=32,s=%d,v=%d,i=5," % (w, h) if i == 0 else b""
    out += b"\x1b_G" + head + b"m=%d;" % (1 if i < len(chunks) - 1 else 0) + c + b"\x1b\\"
os.write(1, out)
print("\nKIMG_DONE")
'''

SIXEL_IMG = r'''
import os
os.write(1, b"\x1bPq#1;2;100;0;0#1!40~-!40~-!40~\x1b\\")
print("\nSIMG_DONE")
'''

HINTS = r'''
import os, time
os.write(1, b"\x1b]12;#ff0000\x1b\\\x1b]22;crosshair\x1b\\")
print("HINTS_SET")
time.sleep(30)
'''

PIXELS = r'''
import os, sys, termios, tty, select, time
fd = sys.stdin.fileno()
old = termios.tcgetattr(fd)
tty.setraw(fd)
os.write(1, b"\x1b[?1000h\x1b[?1006h\x1b[?1016h")
buf = b""
end = time.time() + 8
while time.time() < end:
    r, _, _ = select.select([fd], [], [], 0.05)
    if r:
        buf += os.read(fd, 4096)
        if b"m" in buf.split(b"<")[-1]:
            break
os.write(1, b"\x1b[?1016l\x1b[?1006l\x1b[?1000l")
termios.tcsetattr(fd, termios.TCSADRAIN, old)
print("P_" + buf.decode("latin-1").replace("\x1b", "^"))
'''

failures = 0


def check(cond, msg):
    global failures
    if not cond:
        failures += 1
        print("FAIL: " + msg)
    return cond


def new_home():
    os.makedirs(WORK, exist_ok=True)
    return tempfile.mkdtemp(prefix="cmedit-termgfx-", dir=WORK)


def session(home):
    os.environ["SHELL"] = "/bin/sh"
    os.environ["PS1"] = PROMPT
    os.environ.pop("ENV", None)
    for name, body in (("probe.py", PROBE), ("kimg.py", KITTY_IMG), ("simg.py", SIXEL_IMG),
                       ("hints.py", HINTS), ("pixels.py", PIXELS)):
        with open(os.path.join(home, name), "w") as f:
            f.write(body)
    return RawSession(home, rows=ROWS, cols=COLS)


def open_panel(s, reply):
    s.pump(0.3)
    if reply:
        s.send(reply)
    s.pump(0.5)
    s.send(TOGGLE)
    return check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt in the panel:\n" + s.screen.text())


def run(s, cmd, marker, timeout=10):
    s.type(cmd + "\r")
    ok = s.until(lambda: marker in s.screen.text(), timeout)
    if SHOW:
        print(s.screen.text())
    return ok


def probe_results(s):
    out = {}
    for m in re.finditer(r"R_(\w+)=(\S*)", s.screen.text()):
        out[m.group(1)] = m.group(2)
    return out


def grid_box(s):
    """The panel's grid: rows below the header up to the status bar."""
    lines = s.screen.text().split("\n")
    hdr = next(i for i, l in enumerate(lines) if "^`" in l and "✕" in l)
    return hdr + 1


def finish(s):
    s.send(CTRL_Q)
    s.pump(0.5)
    if not s.reaped:
        s.send(b"\r")   # a running-commands question: Quit is the default
        s.pump(0.5)
    s.close()


APC_RE = re.compile(rb"\x1b_G([^;\x1b]*)(?:;[^\x1b]*)?\x1b\\")


def apcs(raw):
    out = []
    for m in APC_RE.finditer(raw):
        kv = {}
        for part in m.group(1).decode("latin-1").split(","):
            if "=" in part:
                k, v = part.split("=", 1)
                kv[k] = v
        out.append(kv)
    return out


def scenario_kitty():
    s = session(new_home())
    try:
        if not open_panel(s, KITTY_REPLY):
            return
        check(run(s, "python3 probe.py", "R_t18="), "probe did not finish:\n" + s.screen.text())
        r = probe_results(s)
        check(r.get("da1") == "^[?62;4;22c", "panel DA1 should offer sixel: %r" % r.get("da1"))
        check(r.get("kq") == "^_Gi=7;OK^\\", "kitty query should answer OK: %r" % r.get("kq"))
        check(r.get("t16") == "^[6;16;8t", "16t should give the cell: %r" % r.get("t16"))
        m = re.match(r"\^\[8;(\d+);(\d+)t", r.get("t18", ""))
        if check(m, "18t: %r" % r.get("t18")):
            rows, cols = int(m.group(1)), int(m.group(2))
            check(r.get("t14") == "^[4;%d;%dt" % (rows * 16, cols * 8),
                  "14t should be the grid in pixels (%dx%d cells): %r" % (rows, cols, r.get("t14")))
        mark = len(s.raw)
        check(run(s, "python3 kimg.py", "KIMG_DONE"), "kitty picture program did not finish")
        s.pump(0.5)
        after = apcs(bytes(s.raw[mark:]))
        ups = [a for a in after if a.get("a") == "t" and 2800000000 <= int(a.get("i", "0")) < 3000000000]
        if check(ups, "no upload of the panel's picture: %r" % after[:6]):
            iid = ups[0]["i"]
            check(ups[0].get("s") == "40" and ups[0].get("v") == "32", "upload size: %r" % ups[0])
            places = [a for a in after if a.get("a") == "p" and a.get("i") == iid]
            check(places, "no placement of image %s: %r" % (iid, after[:6]))
            # a menu over the screen: the real terminal's placement goes and
            # the picture shows as half-blocks in the panel's cells
            mark = len(s.raw)
            s.send(b"\x1b[21~")    # F10 opens the menu bar
            s.pump(0.5)
            dels = [a for a in apcs(bytes(s.raw[mark:])) if a.get("a") == "d" and a.get("i") == iid]
            check(dels, "the placement stayed under the menu")
            check("\u2580" in s.screen.text() or "\u2584" in s.screen.text(), "no half-blocks under the menu:\n" + s.screen.text())
            if SHOW:
                print(s.screen.text())
            mark = len(s.raw)
            s.send(b"\x1b")
            s.pump(0.5)
            back = [a for a in apcs(bytes(s.raw[mark:])) if a.get("a") == "p" and a.get("i") == iid]
            check(back, "the placement did not come back after the menu")
            mark = len(s.raw)
            check(run(s, "clear; echo CLEARED", "CLEARED"), "clear did not run")
            s.pump(0.5)
            gone = [a for a in apcs(bytes(s.raw[mark:])) if a.get("a") == "d" and a.get("i") == iid]
            check(gone, "clear did not take the placement away")
        print("  kitty: replies %s; picture uploaded and placed, cleared" % sorted(r))
    finally:
        finish(s)


def scenario_sixel():
    s = session(new_home())
    try:
        if not open_panel(s, SIXEL_REPLY):
            return
        check(run(s, "python3 probe.py", "R_t18="), "probe did not finish")
        r = probe_results(s)
        check(r.get("da1") == "^[?62;4;22c", "panel DA1 should offer sixel: %r" % r.get("da1"))
        mark = len(s.raw)
        check(run(s, "python3 simg.py", "SIMG_DONE"), "sixel picture program did not finish")
        s.pump(0.5)
        raw = bytes(s.raw[mark:])
        six = re.findall(rb"\x1bP[0-9;]*q", raw)
        check(six, "the editor painted no sixel")
        check(b"\x1b_G" not in raw, "kitty graphics sent to a sixel terminal")
        print("  sixel: %d sixel paint(s), %d bytes" % (len(six), len(raw)))
        # a real producer, when there is one: ImageMagick's sixel output
        magick = shutil.which("magick")
        png = os.path.join(REPO, "test", "data", "sixel", "pal.png")
        if magick and os.path.exists(png):
            check(run(s, "clear; echo CLEARED", "CLEARED"), "clear did not run")
            mark = len(s.raw)
            check(run(s, "%s %s sixel:-; echo MAGICK_DONE" % (magick, png), "MAGICK_DONE"), "magick did not finish")
            s.pump(0.5)
            raw = bytes(s.raw[mark:])
            check(re.search(rb"\x1bP[0-9;]*q", raw), "magick's sixel was not painted")
            print("  sixel: magick's picture painted (%d bytes out)" % len(raw))
    finally:
        finish(s)


def scenario_silent():
    s = session(new_home())
    try:
        if not open_panel(s, None):
            return
        check(run(s, "python3 probe.py", "R_t18=", 15), "probe did not finish")
        r = probe_results(s)
        check(r.get("da1") == "^[?62;22c", "a silent host's panel offers no sixel: %r" % r.get("da1"))
        check(r.get("kq") == "", "kitty query should get no answer: %r" % r.get("kq"))
        check(r.get("t16") == "^[6;16;8t", "16t from the ioctl cell: %r" % r.get("t16"))
        mark = len(s.raw)
        check(run(s, "python3 kimg.py; python3 simg.py", "SIMG_DONE"), "picture programs did not finish")
        s.pump(0.5)
        raw = bytes(s.raw[mark:])
        check(b"\x1b_G" not in raw and not re.search(rb"\x1bP[0-9;]*q", raw), "graphics sent to a silent terminal")
        print("  silent: replies %r" % r)
    finally:
        finish(s)


def scenario_hints():
    s = session(new_home())
    try:
        if not open_panel(s, None):
            return
        mark = len(s.raw)
        check(run(s, "python3 hints.py", "HINTS_SET"), "hints program did not start")
        s.pump(0.3)
        check(b"\x1b]12;rgb:ff/00/00" in bytes(s.raw[mark:]), "cursor colour not forwarded")
        top = grid_box(s)
        mark = len(s.raw)
        s.send(b"\x1b[<35;%d;%dM" % (20, top + 3))
        s.pump(0.3)
        check(b"\x1b]22;crosshair" in bytes(s.raw[mark:]), "pointer shape not set over the grid")
        mark = len(s.raw)
        s.send(TOGGLE)          # the document takes the keys
        s.pump(0.3)
        raw = bytes(s.raw[mark:])
        m = re.search(rb"\x1b\]12;rgb:([0-9a-f/]+)", raw)
        check(m and m.group(1) != b"ff/00/00", "the theme's cursor colour did not come back: %r" % raw[-200:])
        s.send(TOGGLE)
        s.pump(0.2)
        s.send(b"\x03")
        s.pump(0.3)
        print("  hints: cursor colour and pointer shape forwarded")
    finally:
        finish(s)


def scenario_pixels():
    s = session(new_home())
    try:
        if not open_panel(s, KITTY_REPLY + b"\x1b[?1016;2$y"):
            return
        mark = len(s.raw)
        s.type("python3 pixels.py\r")
        check(s.until(lambda: b"\x1b[?1016h" in bytes(s.raw[mark:]), 5), "the real terminal was not switched to pixels")
        s.pump(0.3)
        top = grid_box(s)
        # a press and release at pixel (101, 7) of grid cell row 2, i.e. the
        # screen's pixel x = 100 + 1, y = (top + 2) * 16 + 7 (1-based reports)
        y = (top + 2) * 16 + 7
        s.send(b"\x1b[<0;%d;%dM" % (101, y + 1))
        s.send(b"\x1b[<0;%d;%dm" % (101, y + 1))
        ok = s.until(lambda: "P_" in s.screen.text(), 6)
        txt = s.screen.text()
        m = re.search(r"P_(\S*)", txt)
        got = m.group(1) if m else None
        if SHOW:
            print(txt)
        check(ok and got, "the program got no report")
        if got:
            gut = None
            # the gutter is whatever is left of the grid; x stays as sent minus it
            mm = re.search(r"\^\[<0;(\d+);(\d+)M", got)
            if check(mm, "no pixel press: %r" % got):
                gx, gy = int(mm.group(1)), int(mm.group(2))
                check(gy == 2 * 16 + 7 + 1, "y should be relative to the grid: %d" % gy)
                check(gx <= 101 and gx >= 101 - 8 * 4, "x relative to the grid: %d" % gx)
                gut = (101 - gx) // 8
            print("  pixels: child got %s (gutter %s cells)" % (got, gut))
    finally:
        finish(s)


SCENARIOS = {
    "kitty": scenario_kitty,
    "sixel": scenario_sixel,
    "silent": scenario_silent,
    "hints": scenario_hints,
    "pixels": scenario_pixels,
}


def main():
    names = sys.argv[1:] or list(SCENARIOS)
    failed = 0
    for n in names:
        before = failures
        print("== " + n)
        try:
            SCENARIOS[n]()
        except Exception as e:  # noqa: BLE001
            check(False, "%s raised %r" % (n, e))
        if failures > before:
            failed += 1
        else:
            print("  ok")
    sys.exit(failed)


if __name__ == "__main__":
    main()
