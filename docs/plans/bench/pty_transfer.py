"""PTY verification of file transfer over the tty (plan 0051, kitty's OSC
5113 file transfer protocol; docs/architecture/file-transfer.md, "File
transfer").

Drives the real ./cmedit binary over a pseudo-terminal (Session of
pty_journal.py, RawSession of pty_svg.py, the capability replies and helpers
of pty_imageedit.py and pty_folderview.py). The fake terminal answers
XTVERSION as kitty 0.35.2 and plays kitty's side of the protocol, from
https://sw.kovidgoyal.net/kitty/file-transfer-protocol/ and kitty's
file_transmission.py as the plan records it: a scratch "computer" of its own
(REMOTE below) stands for the machine the terminal runs on. Its replies
follow what real kitty 0.51.1 sent in the plan's real-kitty run: STARTED and
OK name the terminal's absolute path (n=) and OK its size, sz is left out
for a file that does not exist there, a symbolic link's OK carries the
length of its data, listings number entries from 0 (st=) with pr= the
parent's number, no ft= for regular files and a folder's own size, EISDIR
names the folder, and a cancel mid-download is answered CANCELED, a late
PROGRESS and CANCELED again.

  download  a file whose name is taken there (lands as notes-copy.md, the old
            one untouched), a 3 MB file (checksum), then a folder tree with a
            nested folder and a symbolic link into a folder typed in the
            dialog; the dialog remembers that folder next time.
  upload    "Upload Here..." on the empty grid: two files, one clashing with
            a local name (lands as notes-copy.md), and a folder tree;
            checksums, no temporaries left, the new tiles show.
  declined  the terminal refuses: the status says so, nothing is written on
            either side, and the editor sends nothing after the request;
            the explorer's menus offer the same rows (a file: Download,
            Upload Here; a folder: Download, Upload into Folder).
  cancel_download  Esc while the terminal holds back its acknowledgements:
            the editor sends cancel, says "cancelled", never sends finish.
  cancel_upload    Esc while the terminal holds back data: the status and the
            hint (StopAfterFile) say the stop lands after this file; cancel
            sent, no file and no temporary left in the folder.
  silent    no XTVERSION (kitty graphics only), a non-kitty XTVERSION, kitty
            0.23 and 0.29 (before 0.30 kitty's decoder rejects what we send), and no
            replies at all: no transfer rows in the context menu, a paste of
            foreign paths offers nothing, and not one OSC 5113 byte is sent.
  hint_quit a click on the hint bar's "Esc StopTransfer" cancels; Ctrl+Q
            mid-transfer asks first, then cancels and exits within 3 s.
  esc_stall six replies arrive as a lone ESC, 120 ms of silence, then the
            rest (a slow link): no cancel, nothing typed, the file arrives.
  drop      a bracketed paste of quoted foreign paths and of a file:// URI
            in the folder view offers "Upload N items here?", Enter uploads
            them; a paste of a path that exists here offers nothing.
  work_both a transfer and a copy at once (plan 0050): the hint bar shows
            one Esc button, the copy's; the menu lists Cancel Move or Copy
            and Cancel Transfer; Esc stops the copy, then a click on the
            hint (now StopTransfer) the transfer; Ctrl+Q with both running
            asks once ("Quitting stops both"), cancels the transfer at once
            and exits leaving no part of the copy.

Usage: python3 pty_transfer.py [scenario ...]
Scratch goes under ~/.cache/cmedit-work (/tmp is RAM).
"""

import base64
import fcntl
import hashlib
import os
import shutil
import stat
import sys
import tempfile
import time
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_journal as pj  # noqa: E402
import pty_svg as ps  # noqa: E402
import pty_imageedit as ie  # noqa: E402
import pty_folderview as fv  # noqa: E402

WORK = os.path.expanduser("~/.cache/cmedit-work")
ROWS, COLS = ie.ROWS, ie.COLS
OSC = b"\x1b]5113;"
ST = b"\x1b\\"
XTVERSION_KITTY = b"\x1bP>|kitty(0.35.2)\x1b\\"
XTVERSION_OTHER = b"\x1bP>|WezTerm 20240203-110809-5046fc22\x1b\\"
VHOME = "/home/me"                   # the terminal's home, as it names it

check = ps.check
key = ie.key
ESC = b"\x1b"
ENTER = b"\r"


def b64(b):
    return base64.standard_b64encode(b).rstrip(b"=")


def unb64(v):
    return base64.standard_b64decode(v + b"=" * (-len(v) % 4))


def sha(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def noise(n, seed):
    """Incompressible bytes, reproducibly."""
    out = bytearray()
    h = hashlib.sha256(b"%d" % seed).digest()
    while len(out) < n:
        h = hashlib.sha256(h).digest()
        out += h
    return bytes(out[:n])


class Kitty:
    """The terminal's side of the protocol, attached to a RawSession: OSC
    5113 commands are cut out of what the editor writes (and decoded), the
    rest goes on to the screen; replies are queued and written without
    blocking, so a slow editor never deadlocks the harness."""

    def __init__(self, s, root, allow=True, hold_acks_after=None, hold_data_after=None,
                 confirm_delay=0.3, stall_esc=0):
        self.s = s
        self.stall_esc = stall_esc          # replies whose ESC arrives alone, 120 ms early
        self.confirm_delay = confirm_delay  # the user reading kitty's prompt
        self.deferred = []
        self.root = root                  # real directory standing for "/"
        self.allow = allow
        self.hold_acks_after = hold_acks_after
        self.hold_data_after = hold_data_after
        self.cmds = []                    # every command the editor sent
        self.osc_bytes = 0                # bytes of OSC 5113 seen
        self.sess = None
        self.out = bytearray()
        self.pend = b""
        self.cancels = 0
        self.finishes = 0
        self.counter = 0
        fl = fcntl.fcntl(s.fd, fcntl.F_GETFL)
        fcntl.fcntl(s.fd, fcntl.F_SETFL, fl | os.O_NONBLOCK)
        orig_feed = s.screen.feed

        def feed(data):
            buf = self.pend + data
            rest = bytearray()
            i = 0
            while True:
                j = buf.find(OSC, i)
                if j < 0:
                    # keep a tail that could start an OSC 5113
                    keep = 0
                    for k in range(1, len(OSC)):
                        if buf.endswith(OSC[:k]):
                            keep = k
                    rest += buf[i:len(buf) - keep]
                    self.pend = buf[len(buf) - keep:] if keep else b""
                    break
                rest += buf[i:j]
                e = buf.find(ST, j)
                if e < 0:
                    self.pend = buf[j:]
                    break
                payload = buf[j + len(OSC):e]
                self.osc_bytes += e + 2 - j
                self.command(payload)
                i = e + 2
            if rest:
                orig_feed(bytes(rest))
        s.screen.feed = feed

        orig_pump = s.pump

        def pump(secs=0.0):
            end = time.monotonic() + secs
            while True:
                self.flush()
                orig_pump(max(0.0, min(0.02, end - time.monotonic())))
                if time.monotonic() >= end:
                    self.flush()
                    return
        s.pump = pump
        s.send = self.write

    # ------------------------------------------------------------ plumbing

    def write(self, data):
        self.out += data
        self.flush()

    def flush(self):
        if self.deferred:
            now = time.monotonic()
            due = [f for t, f in self.deferred if t <= now]
            self.deferred = [(t, f) for t, f in self.deferred if t > now]
            for f in due:
                f()
        while self.out:
            try:
                n = os.write(self.s.fd, bytes(self.out[:65536]))
            except BlockingIOError:
                return
            except OSError:
                self.out.clear()
                return
            del self.out[:n]

    def reply(self, **kv):
        parts = []
        for k in ("ac", "id", "fid", "ft", "sz", "st", "n", "d", "status", "pr", "mod", "prm"):
            if k not in kv:
                continue
            v = kv[k]
            if k == "sz" and v == -1:
                continue                  # kitty leaves out a size of -1
            if k in ("n", "st", "d"):
                v = b64(v if isinstance(v, bytes) else v.encode())
            elif k == "status":
                k, v = "st", b64(v.encode())
            else:
                v = str(v).encode()
            parts.append(k.encode() + b"=" + v)
        msg = OSC + b";".join(parts) + ST
        if self.stall_esc > 0:
            # a slow link: the reply's ESC, a pause, then the rest
            self.stall_esc -= 1
            end = time.monotonic() + 5
            while self.out and time.monotonic() < end:
                self.flush()
                time.sleep(0.005)
            os.write(self.s.fd, msg[:1])
            time.sleep(0.12)
            msg = msg[1:]
        self.out += msg

    def status(self, sid, st, fid=None, **kv):
        if fid:
            kv["fid"] = fid
        self.reply(ac="status", id=sid, st=st, **kv)

    def real(self, vpath):
        """The real path of a path on the terminal's computer."""
        if vpath == "~" or vpath.startswith("~/"):
            vpath = VHOME + vpath[1:]
        elif not vpath.startswith("/"):
            vpath = VHOME + "/" + vpath
        return os.path.normpath(self.root + "/" + vpath)

    def virt(self, real):
        return "/" + os.path.relpath(real, self.root)

    # ------------------------------------------------------------ protocol

    def command(self, payload):
        c = {}
        for part in payload.split(b";"):
            k, _, v = part.partition(b"=")
            k = k.decode()
            if k in ("n", "st", "d"):
                v = unb64(v)
            c[k] = v
        self.cmds.append(c)
        ac = c.get("ac", b"").decode()
        sid = c.get("id", b"").decode()
        # As kitty's file_transmission.py: a session asks the user at once
        # (answered confirm_delay later); until then any command but cancel
        # drops it, and a cancel drops it without a reply. A refused
        # session is gone: what follows for its id is ignored.
        if ac in ("send", "receive"):
            self.counter = 0
            self.sess = {"kind": ac, "id": sid, "files": {}, "accepted": False,
                         "n": int(c.get("sz", b"0")), "specs": [], "listed": False}
            self.deferred.append((time.monotonic() + self.confirm_delay, lambda: self.confirm(sid)))
        elif ac == "cancel":
            self.cancels += 1
            if self.sess and self.sess["id"] == sid:
                for f in self.sess.get("files", {}).values():
                    if f.get("fh"):
                        f["fh"].close()       # kitty leaves what it wrote
                if self.sess["accepted"]:
                    self.status(sid, "CANCELED")
                    if self.sess["kind"] == "send" and self.sess.get("last_fid"):
                        # seen from kitty 0.51.1 after a cancel mid-download:
                        # CANCELED, a late PROGRESS, CANCELED again
                        self.status(sid, "PROGRESS", self.sess["last_fid"], sz=self.sess.get("last_sz", 0))
                        self.status(sid, "CANCELED")
                self.sess = None
        elif ac == "finish":
            self.finishes += 1
            self.sess = None
        elif self.sess and self.sess["id"] == sid:
            if self.sess["kind"] == "send":
                if not self.sess["accepted"]:
                    self.sess = None          # "received for pending id, aborting"
                    return
                self.on_send(c, sid)
            else:
                self.on_receive(c, sid)

    def confirm(self, sid):
        sess = self.sess
        if not sess or sess["id"] != sid:
            return
        if not self.allow:
            self.sess = None
            self.status(sid, "EPERM:User refused the transfer")
            return
        sess["accepted"] = True
        self.status(sid, "OK")
        if sess["kind"] == "receive" and len(sess["specs"]) >= sess["n"]:
            self.list_specs(sid)

    def on_send(self, c, sid):
        ac = c["ac"].decode()
        fid = c.get("fid", b"").decode()
        files = self.sess["files"]
        if ac == "file":
            name = c.get("n", b"").decode()
            path = self.real(name)
            ft = c.get("ft", b"regular").decode()
            if ft == "directory":
                os.makedirs(path, exist_ok=True)
                self.status(sid, "OK", fid, n=self.virt(path))
                return
            if os.path.isdir(path) and ft == "regular":
                self.status(sid, "EISDIR:Cannot replace the existing directory %s with a file"
                            % self.virt(path), fid)
                return
            exists = os.path.lexists(path)
            files[fid] = {"path": path, "ft": ft, "zip": c.get("zip") == b"zlib",
                          "z": zlib.decompressobj(), "fh": None, "written": 0, "buf": b"",
                          "mod": int(c.get("mod", b"-1")), "prm": int(c.get("prm", b"-1"))}
            if ft == "regular":
                # (kitty 0.51.1: n= its absolute path; sz= left out for a new file)
                self.status(sid, "STARTED", fid, n=self.virt(path), sz=os.path.getsize(path) if exists else -1)
        elif ac in ("data", "end_data"):
            f = files.get(fid)
            if f is None:
                self.status(sid, "EINVAL:Unknown file id", fid)
                return
            d = c.get("d", b"")
            if f["ft"] == "symlink":
                f["buf"] += d
                if ac == "end_data":
                    tgt = f["buf"]
                    if tgt.startswith(b"path:"):
                        os.makedirs(os.path.dirname(f["path"]), exist_ok=True)
                        os.symlink(tgt[5:].decode(), f["path"])
                    # kitty reports the link's data length as its size
                    self.status(sid, "OK", fid, n=self.virt(f["path"]), sz=len(tgt))
                    del files[fid]
                return
            if f["fh"] is None:
                os.makedirs(os.path.dirname(f["path"]), exist_ok=True)
                f["fh"] = open(f["path"], "wb")     # kitty writes in place
            out = f["z"].decompress(d) if f["zip"] else d
            if ac == "end_data" and f["zip"]:
                out += f["z"].flush()
            f["fh"].write(out)
            f["written"] += len(out)
            if ac == "end_data":
                f["fh"].close()
                if f["prm"] >= 0:
                    os.chmod(f["path"], f["prm"] & 0o7777)
                if f["mod"] >= 0:
                    os.utime(f["path"], ns=(f["mod"], f["mod"]))
                self.status(sid, "OK", fid, n=self.virt(f["path"]), sz=f["written"])
                del files[fid]
            else:
                self.sess["last_fid"], self.sess["last_sz"] = fid, f["written"]
                if self.hold_acks_after is None or f["written"] <= self.hold_acks_after:
                    self.status(sid, "PROGRESS", fid, sz=f["written"])

    def entry(self, sid, spec, real, ft, parent=""):
        idx = str(self.counter)           # kitty numbers a listing from 0
        self.counter += 1
        st = os.lstat(real)
        # as kitty 0.51.1 lists: fid the spec's id, st the entry's index, pr
        # its parent's index, ft left out for a regular file, a folder's
        # size its st_size (4096 here)
        kv = {"fid": spec, "status": idx, "n": self.virt(real),
              "sz": st.st_size, "mod": st.st_mtime_ns, "prm": stat.S_IMODE(st.st_mode)}
        if ft != "regular":
            kv["ft"] = ft
        if parent:
            kv["pr"] = parent
        self.reply(ac="file", id=sid, **kv)
        return idx

    def on_receive(self, c, sid):
        sess = self.sess
        ac = c["ac"].decode()
        fid = c.get("fid", b"").decode()
        if ac != "file":
            return
        name = c.get("n", b"").decode()
        if not sess["listed"]:
            sess["specs"].append((fid, name))
            if len(sess["specs"]) >= sess["n"] and sess["accepted"]:
                self.list_specs(sid)
            return
        self.send_file(c, sid, fid, name)

    def list_specs(self, sid):
        sess = self.sess
        sess["listed"] = True
        for spec, nm in sess["specs"]:
            p = self.real(nm)
            if os.path.isdir(p):
                top = self.entry(sid, spec, p, "directory")
                stack = [(p, top)]
                while stack:
                    d, pid = stack.pop()
                    for child in sorted(os.listdir(d)):
                        q = os.path.join(d, child)
                        if os.path.isdir(q):
                            stack.append((q, self.entry(sid, spec, q, "directory", pid)))
                        elif os.path.isfile(q):
                            self.entry(sid, spec, q, "regular", pid)
            elif os.path.isfile(p):
                self.entry(sid, spec, p, "regular")
            else:
                self.status(sid, "ENOENT:Failed to read spec", spec)
        self.status(sid, "OK", n=VHOME)

    def send_file(self, c, sid, fid, name):
        # a request for a file's data
        p = self.real(name)
        if not os.path.isfile(p):
            self.status(sid, "ENOENT:Does not exist", fid)
            self.sess = None
            return
        with open(p, "rb") as f:
            body = f.read()
        if c.get("zip") == b"zlib":
            body = zlib.compress(body, 6)
        chunks = [body[i:i + 4096] for i in range(0, len(body), 4096)] or [b""]
        for k, ch in enumerate(chunks):
            if self.hold_data_after is not None and k >= self.hold_data_after:
                return                        # hold the rest until cancel
            last = k == len(chunks) - 1
            self.reply(ac="end_data" if last else "data", id=sid, fid=fid, d=ch)


# ---------------------------------------------------------------- helpers

def new_home():
    os.makedirs(WORK, exist_ok=True)
    return tempfile.mkdtemp(prefix="cmedit-transfer-", dir=WORK)


def start(home, args, version=XTVERSION_KITTY, graphics=ie.KITTY_REPLY, **kitty):
    fv.terminal_font(home)
    remote = os.path.join(home, "remote")
    os.makedirs(remote + VHOME, exist_ok=True)
    s = ie.session(home, args, None, decrqm=None)
    k = Kitty(s, remote, **kitty)
    check(s.until(lambda: ie.GFX_PROBE in s.raw, 20), "the editor never sent its probes")
    reply = (version or b"") + (graphics or b"")
    if reply:
        s.send(reply)
    return s, k, remote + VHOME


def make_local(home):
    d = os.path.join(home, "proj")
    os.makedirs(os.path.join(d, "alpha", "sub"))
    with open(os.path.join(d, "notes.md"), "w") as f:
        f.write("# Notes\n\nlocal notes\n")
    with open(os.path.join(d, "big.bin"), "wb") as f:
        f.write(noise(3 * 1024 * 1024, 1))
    with open(os.path.join(d, "alpha", "inner.txt"), "w") as f:
        f.write("inside\n" * 3000)
    with open(os.path.join(d, "alpha", "sub", "deep.bin"), "wb") as f:
        f.write(noise(70000, 2))
    open(os.path.join(d, "alpha", "sub", "empty"), "w").close()
    os.symlink("inner.txt", os.path.join(d, "alpha", "link"))
    return d


def status(s):
    return "".join(s.screen.grid[ROWS - 2])


def ctx_on(s, name):
    """Right-click the tile labelled @name@ and wait for its menu."""
    pos = fv.tile_label(s, name)
    check(pos, "no %s tile" % name)
    x, y = pos
    s.send(b"\x1b[<2;%d;%dM\x1b[<2;%d;%dm" % (x, y - 2, x, y - 2))
    check(s.until(lambda: fv.has(s, "Copy Path"), 5), "no context menu on %s" % name)


def ctx_empty(s):
    x, y = COLS - 12, ROWS - 5
    s.send(b"\x1b[<2;%d;%dM\x1b[<2;%d;%dm" % (x, y, x, y))
    check(s.until(lambda: fv.has(s, "New File") or fv.has(s, "Upload Here"), 5), "no context menu on the grid")


def pick(s, label):
    pos = fv.find_cell(s, label)
    check(pos, "no menu row %r" % label)
    cx, cy = pos
    s.send(b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (cx + 1, cy, cx + 1, cy))
    s.pump(0.3)


def field_text(s, prefix):
    for row in s.screen.grid:
        line = "".join(row)
        i = line.find(prefix)
        if i >= 0:
            return line[i + len(prefix):].strip(" │|[]")
    return None


def wait_view(s):
    check(s.until(lambda: fv.has(s, "notes.md") and fv.has(s, "Search"), 20), "the folder view never showed")
    ie.wait_quiet(s, 0.6)


def wait_status(s, needle, timeout=30):
    check(s.until(lambda: needle in status(s), timeout),
          "status never said %r: %r" % (needle, status(s).strip()))


def acs(k, since=0):
    return [c.get("ac", b"").decode() for c in k.cmds[since:]]


def run(fn):
    home = new_home()
    s = None
    try:
        s = fn(home)
    except Exception:
        if ie.LAST[0] is not None:
            fv.dump(ie.LAST[0])
        raise
    finally:
        if ie.LAST[0] is not None:
            ie.LAST[0].close()
            ie.LAST[0] = None
        shutil.rmtree(home, ignore_errors=True)


# ---------------------------------------------------------------- scenarios

def scenario_download(home):
    d = make_local(home)
    s, k, rhome = start(home, [d])
    wait_view(s)
    os.makedirs(os.path.join(rhome, "Downloads"))
    with open(os.path.join(rhome, "Downloads", "notes.md"), "w") as f:
        f.write("theirs\n")
    # a file whose name is taken there
    ctx_on(s, "notes.md")
    check(fv.has(s, "Download to This Computer"), "no Download row on a file tile")
    pick(s, "Download to This Computer")
    check(s.until(lambda: fv.has(s, "Save in:"), 5), "no destination dialog")
    check("~/Downloads/" in (field_text(s, "Save in:") or ""), "the dialog does not offer ~/Downloads/: %r"
          % field_text(s, "Save in:"))
    key(s, ENTER, 0.3)
    wait_status(s, "Downloaded")
    got = os.path.join(rhome, "Downloads", "notes-copy.md")
    check(os.path.isfile(got) and sha(got) == sha(os.path.join(d, "notes.md")), "notes-copy.md wrong or missing")
    with open(os.path.join(rhome, "Downloads", "notes.md")) as f:
        check(f.read() == "theirs\n", "the file already there was overwritten")
    check("notes-copy.md" in status(s), "the status does not name the new name: %r" % status(s).strip())
    # a 3 MB file
    n0 = len(k.cmds)
    ctx_on(s, "big.bin")
    pick(s, "Download to This Computer")
    check(s.until(lambda: fv.has(s, "Save in:"), 5), "no destination dialog")
    key(s, ENTER, 0.3)
    wait_status(s, "Downloaded", 60)
    got = os.path.join(rhome, "Downloads", "big.bin")
    check(os.path.isfile(got) and sha(got) == sha(os.path.join(d, "big.bin")), "big.bin differs")
    datas = [c for c in k.cmds[n0:] if c.get("ac") in (b"data", b"end_data")]
    check(datas and all(len(c.get("d", b"")) <= 4096 for c in datas), "a data chunk over 4096 bytes")
    check(acs(k, n0)[-1] == "finish", "the session did not end with finish")
    # a folder tree, into a folder typed in the dialog
    ctx_on(s, "alpha")
    pick(s, "Download to This Computer")
    check(s.until(lambda: fv.has(s, "Save in:"), 5), "no destination dialog")
    # (the click's release already ended the seeded value's replace-on-type)
    for _ in range(len("~/Downloads/") + 2):
        key(s, b"\x7f", 0.03)
    s.type("~/Got")
    key(s, ENTER, 0.3)
    wait_status(s, "Downloaded", 60)
    base = os.path.join(rhome, "Got", "alpha")
    for rel in ("inner.txt", "sub/deep.bin", "sub/empty"):
        p = os.path.join(base, rel)
        check(os.path.isfile(p) and sha(p) == sha(os.path.join(d, "alpha", rel)), "alpha/%s differs" % rel)
    check(os.path.islink(os.path.join(base, "link")) and os.readlink(os.path.join(base, "link")) == "inner.txt",
          "the link did not go as a link")
    check(any(c.get("zip") == b"zlib" for c in k.cmds), "nothing was compressed")
    # the folder typed is remembered
    ctx_on(s, "notes.md")
    pick(s, "Download to This Computer")
    check(s.until(lambda: fv.has(s, "Save in:"), 5), "no destination dialog")
    check("~/Got" in (field_text(s, "Save in:") or ""), "the dialog forgot ~/Got: %r" % field_text(s, "Save in:"))
    key(s, ESC, 0.3)
    print("  %d commands, %d bytes of OSC 5113" % (len(k.cmds), k.osc_bytes))
    return s


def scenario_upload(home):
    d = make_local(home)
    s, k, rhome = start(home, [d])
    wait_view(s)
    up = os.path.join(rhome, "up")
    os.makedirs(os.path.join(up, "pics", "more"))
    with open(os.path.join(up, "a.txt"), "w") as f:
        f.write("from the terminal\n" * 1000)
    with open(os.path.join(up, "notes.md"), "w") as f:
        f.write("their notes\n")
    with open(os.path.join(up, "pics", "p.bin"), "wb") as f:
        f.write(noise(200000, 3))
    with open(os.path.join(up, "pics", "more", "q.txt"), "w") as f:
        f.write("q\n")
    mine = sha(os.path.join(d, "notes.md"))
    ctx_empty(s)
    check(fv.has(s, "Upload Here"), "no Upload Here row on the grid")
    pick(s, "Upload Here")
    check(s.until(lambda: fv.has(s, "Paths:"), 5), "no upload dialog")
    s.type("~/up/a.txt '~/up/notes.md' up/pics")
    key(s, ENTER, 0.3)
    wait_status(s, "Uploaded", 60)
    check(sha(os.path.join(d, "notes.md")) == mine, "the local notes.md was overwritten")
    pairs = [("a.txt", "a.txt"), ("notes-copy.md", "notes.md"), ("pics/p.bin", "pics/p.bin"),
             ("pics/more/q.txt", "pics/more/q.txt")]
    for here, there in pairs:
        p = os.path.join(d, here)
        check(os.path.isfile(p) and sha(p) == sha(os.path.join(up, there)), "%s differs or is missing" % here)
    left = [n for _, _, fs in os.walk(d) for n in fs if "cmedit-part" in n]
    check(not left, "temporaries left: %r" % left)
    check(s.until(lambda: fv.has(s, "notes-copy.md"), 10), "the view does not show notes-copy.md")
    check(acs(k)[-1] == "finish", "the session did not end with finish")
    return s


def scenario_declined(home):
    d = make_local(home)
    s, k, rhome = start(home, [d], allow=False)
    wait_view(s)
    ctx_on(s, "notes.md")
    pick(s, "Download to This Computer")
    check(s.until(lambda: fv.has(s, "Save in:"), 5), "no destination dialog")
    key(s, ENTER, 0.3)
    wait_status(s, "refused")
    ie.wait_quiet(s, 0.5)
    check(acs(k) == ["send"], "commands after a refusal: %r" % acs(k))
    check(not os.path.exists(os.path.join(rhome, "Downloads")), "something was written there")
    n0 = len(k.cmds)
    ctx_empty(s)
    pick(s, "Upload Here")
    check(s.until(lambda: fv.has(s, "Paths:"), 5), "no upload dialog")
    s.type("~/x.txt")
    key(s, ENTER, 0.3)
    wait_status(s, "refused")
    ie.wait_quiet(s, 0.5)
    check(acs(k, n0) == ["receive", "file"], "commands after a refused upload: %r" % acs(k, n0))
    check(sorted(os.listdir(d)) == ["alpha", "big.bin", "notes.md"], "something was written here")
    # the explorer offers the same rows: a file, then a folder
    for name, rows in (("notes.md", ("Download to This Computer", "Upload Here")),
                       ("alpha", ("Download to This Computer", "Upload into Folder"))):
        x, y = fv.find_cell(s, name)
        check(x < 30, "no explorer row for %s" % name)
        s.send(b"\x1b[<2;%d;%dM\x1b[<2;%d;%dm" % (x + 1, y, x + 1, y))
        check(s.until(lambda: fv.has(s, "Copy Path"), 5), "no explorer menu on %s" % name)
        for r in rows:
            check(fv.has(s, r), "the explorer menu on %s lacks %r" % (name, r))
        key(s, ESC, 0.3)
    return s


def scenario_cancel_download(home):
    d = make_local(home)
    with open(os.path.join(d, "huge.bin"), "wb") as f:
        f.write(noise(8 * 1024 * 1024, 4))
    s, k, rhome = start(home, [d], hold_acks_after=1024 * 1024)
    wait_view(s)
    ctx_on(s, "huge.bin")
    pick(s, "Download to This Computer")
    check(s.until(lambda: fv.has(s, "Save in:"), 5), "no destination dialog")
    key(s, ENTER, 0.3)
    wait_status(s, "Downloading 1/1")
    check(s.until(lambda: sum(1 for c in k.cmds if c.get("ac") == b"data") > 300, 20), "the data never flowed")
    ie.wait_quiet(s, 0.5)
    sent = sum(len(c.get("d", b"")) for c in k.cmds if c.get("ac") == b"data")
    check(sent < 3 * 1024 * 1024, "the editor ignored the window: %d bytes unacknowledged" % sent)
    check("StopTransfer" in "".join(s.screen.grid[ROWS - 1]), "no Esc StopTransfer hint while transferring")
    key(s, ESC, 0.3)
    wait_status(s, "cancelled")
    check("cancel" in acs(k) and "finish" not in acs(k), "no cancel, or a finish: %r" % acs(k)[-3:])
    check("StopTransfer" not in "".join(s.screen.grid[ROWS - 1]), "the StopTransfer hint outlived the transfer")
    print("  %d KiB sent before the window closed" % (sent // 1024))
    return s


def scenario_cancel_upload(home):
    d = make_local(home)
    s, k, rhome = start(home, [d], hold_data_after=40)
    wait_view(s)
    with open(os.path.join(rhome, "huge.bin"), "wb") as f:
        f.write(noise(12 * 1024 * 1024, 5))
    before = sorted(os.listdir(d))
    ctx_empty(s)
    pick(s, "Upload Here")
    check(s.until(lambda: fv.has(s, "Paths:"), 5), "no upload dialog")
    s.type("~/huge.bin")
    key(s, ENTER, 0.3)
    wait_status(s, "Uploading 1/1")
    ie.wait_quiet(s, 0.5)
    # an upload's stop waits for the data kitty queued ahead of it: said so
    check("Esc stops" in status(s), "the status does not say how a stop lands: %r" % status(s).strip())
    check("StopAfterFile" in "".join(s.screen.grid[ROWS - 1]), "no Esc StopAfterFile hint during an upload")
    key(s, ESC, 0.3)
    wait_status(s, "cancelled")
    check("cancel" in acs(k) and "finish" not in acs(k), "no cancel, or a finish: %r" % acs(k)[-3:])
    ie.wait_quiet(s, 0.5)
    check(sorted(os.listdir(d)) == before, "left behind: %r" % sorted(set(os.listdir(d)) - set(before)))
    hidden = [n for n in os.listdir(d) if "cmedit-part" in n]
    check(not hidden, "a temporary was left: %r" % hidden)
    return s


def silent_case(home, version, graphics, label):
    d = make_local(home)
    s, k, _ = start(home, [d], version=version, graphics=graphics)
    if graphics:
        wait_view(s)
        ctx_on(s, "notes.md")
        check(not fv.has(s, "This Computer"), "%s: a Download row" % label)
        key(s, ESC, 0.3)
        s.send(b"\x1b[200~'/Users/me/Pictures/a.png'\x1b[201~")
        s.pump(0.8)
        check(not fv.has(s, "Upload 1 item"), "%s: a drop was offered" % label)
    else:
        check(s.until(lambda: fv.has(s, "notes.md"), 20), "%s: the explorer never listed the folder" % label)
        s.send(b"\x1b[200~'/Users/me/Pictures/a.png'\x1b[201~")
        ie.wait_quiet(s, 1.0)
    check(k.osc_bytes == 0 and not k.cmds and OSC not in s.raw, "%s: OSC 5113 was sent" % label)
    s.close()
    ie.LAST[0] = None


def scenario_silent(home):
    for version, graphics, label in ((None, ie.KITTY_REPLY, "graphics, no XTVERSION"),
                                     (XTVERSION_OTHER, ie.KITTY_REPLY, "another terminal"),
                                     (b"\x1bP>|kitty(0.23.1)\x1b\\", ie.KITTY_REPLY, "kitty 0.23"),
                                     (b"\x1bP>|kitty(0.29.2)\x1b\\", ie.KITTY_REPLY, "kitty 0.29"),
                                     (None, None, "no replies")):
        sub = tempfile.mkdtemp(prefix="silent-", dir=home)
        silent_case(sub, version, graphics, label)
    return None


def scenario_drop(home):
    d = make_local(home)
    s, k, rhome = start(home, [d])
    wait_view(s)
    pics = os.path.join(rhome, "..", "..", "Users", "me", "Pictures")
    os.makedirs(pics)
    with open(os.path.join(pics, "drop me.png"), "wb") as f:
        f.write(noise(50000, 6))
    with open(os.path.join(pics, "b.txt"), "w") as f:
        f.write("bee\n")
    # a path that exists here: left alone
    s.send(b"\x1b[200~'" + os.path.join(d, "notes.md").encode() + b"'\x1b[201~")
    s.pump(0.8)
    check(not fv.has(s, "Upload 1 item"), "a local path was offered for upload")
    check(not k.cmds, "commands for a local path: %r" % acs(k))
    # quoted foreign paths
    s.send(b"\x1b[200~'/Users/me/Pictures/drop me.png' /Users/me/Pictures/b.txt\x1b[201~")
    check(s.until(lambda: fv.has(s, "Upload 2 items"), 5), "no upload offer for two dropped files")
    key(s, ENTER, 0.3)
    wait_status(s, "Uploaded", 30)
    for n in ("drop me.png", "b.txt"):
        p = os.path.join(d, n)
        check(os.path.isfile(p) and sha(p) == sha(os.path.join(pics, n)), "%s differs or is missing" % n)
    # a file:// URI, percent-encoded
    s.send(b"\x1b[200~file:///Users/me/Pictures/drop%20me.png\x1b[201~")
    check(s.until(lambda: fv.has(s, "Upload 1 item"), 5), "no upload offer for a file:// URI")
    key(s, ENTER, 0.3)
    check(s.until(lambda: os.path.isfile(os.path.join(d, "drop me-copy.png")), 30), "the second drop did not land beside the first")
    return s


def held_download(s, k, name="huge.bin"):
    ctx_on(s, name)
    pick(s, "Download to This Computer")
    check(s.until(lambda: fv.has(s, "Save in:"), 5), "no destination dialog")
    n = sum(1 for c in k.cmds if c.get("ac") == b"data")
    key(s, ENTER, 0.3)
    wait_status(s, "Downloading 1/1")
    check(s.until(lambda: sum(1 for c in k.cmds if c.get("ac") == b"data") > n + 300, 20), "the data never flowed")
    ie.wait_quiet(s, 0.5)


def scenario_hint_quit(home):
    d = make_local(home)
    with open(os.path.join(d, "huge.bin"), "wb") as f:
        f.write(noise(8 * 1024 * 1024, 4))
    s, k, rhome = start(home, [d], hold_acks_after=1024 * 1024)
    wait_view(s)
    # the hint bar's "Esc StopTransfer" is a button
    held_download(s, k)
    row = "".join(s.screen.grid[ROWS - 1])
    i = row.find("StopTransfer")
    check(i >= 0, "no StopTransfer hint")
    s.send(b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (i + 3, ROWS, i + 3, ROWS))
    wait_status(s, "cancelled")
    check(k.cancels == 1, "the hint click sent %d cancels" % k.cancels)
    # quitting mid-transfer asks, then cancels and exits promptly
    held_download(s, k)
    key(s, b"\x11", 0.3)
    check(s.until(lambda: fv.has(s, "Quitting stops it"), 5), "no quit confirmation")
    check(k.cancels == 1, "the question already cancelled")
    t0 = time.monotonic()
    key(s, ENTER, 0.1)
    check(s.until(lambda: s.reap(), 6), "the editor did not exit")
    took = time.monotonic() - t0
    check(k.cancels == 2, "quitting sent no cancel")
    check(took < 3.0, "exit took %.1f s" % took)
    print("  exited %.2f s after Quit" % took)
    return s


def scenario_esc_stall(home):
    d = make_local(home)
    s, k, rhome = start(home, [d], stall_esc=6)
    wait_view(s)
    ctx_on(s, "notes.md")
    pick(s, "Download to This Computer")
    check(s.until(lambda: fv.has(s, "Save in:"), 5), "no destination dialog")
    key(s, ENTER, 0.3)
    wait_status(s, "Downloaded", 30)
    check(k.cancels == 0, "a reply's lone ESC cancelled the transfer")
    check(not fv.has(s, "5113"), "a reply was typed in")
    got = os.path.join(rhome, "Downloads", "notes.md")
    check(os.path.isfile(got) and sha(got) == sha(os.path.join(d, "notes.md")), "notes.md differs")
    return s


def hint_row(s):
    return "".join(s.screen.grid[ROWS - 1])


def start_big_copy(s):
    """Copy big4.bin (4 GB, sparse) beside itself: a move or copy (plan 0050)
    that runs for seconds, cancelled long before it is written out."""
    fv.click_at(s, fv.tile_label(s, "big4.bin"))
    key(s, b"\x03", 0.15)                       # Ctrl+C
    key(s, b"\x16", 0.05)                       # Ctrl+V: big4-copy.bin
    check(s.until(lambda: "Esc Stop " in hint_row(s), 5),
          "no Esc Stop hint for the copy: %r" % hint_row(s).strip())


def scenario_work_both(home):
    """A transfer and a move or copy at once (plans 0050 and 0051): Esc and
    the hint bar take the copy first, then the transfer; the menu lists both
    cancels; quitting asks once and stops both."""
    d = make_local(home)
    with open(os.path.join(d, "huge.bin"), "wb") as f:
        f.write(noise(8 * 1024 * 1024, 4))
    with open(os.path.join(d, "big4.bin"), "wb") as f:
        f.truncate(4 * 1024 * 1024 * 1024)      # sparse: reads are cheap
    before = sorted(os.listdir(d))
    s, k, rhome = start(home, [d], hold_acks_after=1024 * 1024)
    wait_view(s)
    held_download(s, k)
    check("StopTransfer" in hint_row(s), "no StopTransfer hint")
    start_big_copy(s)
    check("StopTransfer" not in hint_row(s), "two Esc stop buttons: %r" % hint_row(s).strip())
    # both cancels at the top of the menu; only the copy's names Esc
    key(s, b"\x1b[21;2~", 0.3)                 # Shift+F10
    check(s.until(lambda: fv.has(s, "Cancel Move or Copy") and fv.has(s, "Cancel Transfer"), 5),
          "the menu lacks a cancel row")
    check(not fv.has(s, "Download to This Computer"), "Download offered while a transfer runs")
    key(s, ESC, 0.3)                              # closes the menu only
    check(k.cancels == 0 and "Esc Stop " in hint_row(s), "Esc on the menu stopped something")
    # the first Esc stops the copy, not the transfer
    key(s, ESC, 0.3)
    check(s.until(lambda: "StopTransfer" in hint_row(s), 5),
          "the hint did not move on to the transfer: %r" % hint_row(s).strip())
    check(k.cancels == 0, "the first Esc cancelled the transfer")
    # the second, as a click on the hint, stops the transfer
    row = hint_row(s)
    i = row.find("StopTransfer")
    s.send(b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (i + 3, ROWS, i + 3, ROWS))
    wait_status(s, "cancelled")
    check(k.cancels == 1, "the hint click sent %d cancels" % k.cancels)
    ie.wait_quiet(s, 0.5)
    left = sorted(set(os.listdir(d)) - set(before))
    check(not left, "the cancelled copy left %r" % left)
    # quitting with both running: one question naming both, then both stop
    held_download(s, k)
    start_big_copy(s)
    key(s, b"\x11", 0.3)                       # Ctrl+Q
    check(s.until(lambda: fv.has(s, "Quitting stops both"), 5), "no single question naming both")
    check(k.cancels == 1, "the question already cancelled")
    t0 = time.monotonic()
    key(s, ENTER, 0.0)
    # the transfer's cancel goes out at once, while the screen is live
    check(s.until(lambda: k.cancels == 2, 3), "quitting sent no cancel to the transfer")
    tc = time.monotonic() - t0
    # the exit waits for the copy to stop and remove its part: a moment
    # (parts are never truncated, so the kernel does not flush them on
    # close and the unlink has no writeback to wait for; and the unlink is
    # a safe call: pty_folderview.py slow_unlink)
    check(s.until(lambda: s.reap(), 5), "the editor did not exit")
    took = time.monotonic() - t0
    left = sorted(set(os.listdir(d)) - set(before))
    check(not left, "quitting left %r" % left)
    print("  transfer cancelled %.2f s after Stop and Quit, exited after %.2f s" % (tc, took))
    return s


SCENARIOS = [("download", scenario_download), ("upload", scenario_upload),
             ("declined", scenario_declined), ("cancel_download", scenario_cancel_download),
             ("cancel_upload", scenario_cancel_upload), ("silent", scenario_silent),
             ("drop", scenario_drop), ("hint_quit", scenario_hint_quit),
             ("esc_stall", scenario_esc_stall), ("work_both", scenario_work_both)]


def main():
    if not os.path.exists(pj.BINARY):
        print("build ./cmedit first (make)")
        return 1
    only = sys.argv[1:]
    failed = 0
    for name, fn in SCENARIOS:
        if only and name not in only:
            continue
        print(name)
        try:
            run(fn)
            print("  PASS")
        except pj.Failure as e:
            failed += 1
            print("  FAIL: %s" % e)
    print("%d failed" % failed)
    return failed


if __name__ == "__main__":
    sys.exit(main())
