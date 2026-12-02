#!/usr/bin/env python3
"""Generate a linker section-ordering file that keeps cmedit's resident code small.

    link-order.py PASS1_BINARY PASS1_MAP ORDER_OUT [--no-profile]

Why. GHC puts every closure's info table directly in front of its code, in
.text. A major collection reads the info table of every static closure
reachable from `main` -- about 45,000 of them, in every module, whether or not
that module's feature was ever used. Left where the linker drops them, those
reads land on ~3,300 pages scattered over the whole image, and the kernel maps
64 KiB around each one (fault-around), so ~39 of 53 MiB of code ends up
resident for an editor showing one text file. Packing the sections the
collector reads, and the ones startup executes, next to each other cut that to
~25 MiB with no runtime cost at all (measurements: docs/plans/completed, the
memory-footprint plan).

How. `make static` links twice. Pass 1 is unstripped, has a link map, and
includes packaging/link-profile-hook.c. From it this script derives:

  gc    the .text input sections holding an info table the collector reads,
        found by walking the static closure graph in the ELF image the way
        the RTS's evacuate/scavenge_static do (deterministic);
  hot   the sections on pages that startup and ordinary editing execute,
        found by running the pass-1 binary in a PTY from a cold page cache
        and reading /proc/PID/pagemap (a profile; skipped with --no-profile
        or when it cannot be trusted, which only costs some of the benefit).

and writes them in the order: hot and not gc; gc and hot (largest first); gc
only (smallest first, so the many tiny ones share pages). Everything else
follows in the linker's own order. Pass 2 links the shipped binary with
`--section-ordering-file` (GNU ld 2.43+).

A wrong or stale order file cannot break the binary: it only changes where
sections sit.
"""

import bisect
import fcntl
import os
import pty
import re
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import time

PAGE = 4096
HOOK_OBJECT = "link-profile-hook.o"

# GHC 9.6 closure types (rts/include/rts/storage/ClosureTypes.h).
CONSTR_WITH_PTRS = {1, 2, 4, 5}     # CONSTR, CONSTR_1_0, CONSTR_2_0, CONSTR_1_1
FUN_STATIC = 14
THUNK_STATIC = 21


def log(msg):
    print("link-order: " + msg, file=sys.stderr)


# ---------------------------------------------------------------------------
# ELF image

class Image:
    def __init__(self, path):
        self.data = open(path, "rb").read()
        d = self.data
        if d[:4] != b"\x7fELF" or d[4] != 2 or d[5] != 1:
            raise SystemExit("link-order: not a little-endian ELF64: " + path)
        phoff, = struct.unpack_from("<Q", d, 0x20)
        phentsize, phnum = struct.unpack_from("<HH", d, 0x36)
        self.segs = []
        self.text = self.rw = None
        for i in range(phnum):
            ptype, flags, off, vaddr, _, filesz, _, _ = struct.unpack_from(
                "<IIQQQQQQ", d, phoff + i * phentsize)
            if ptype != 1:                       # PT_LOAD
                continue
            self.segs.append((vaddr, off, filesz))
            if flags & 1 and self.text is None:  # executable
                self.text = (vaddr, vaddr + filesz)
            if flags & 2 and self.rw is None:    # writable
                self.rw = (vaddr, vaddr + filesz)
        if self.text is None or self.rw is None:
            raise SystemExit("link-order: no text/data segment in " + path)

    def off(self, v):
        for va, o, sz in self.segs:
            if va <= v < va + sz:
                return o + (v - va)
        return None

    def u64(self, v):
        o = self.off(v)
        return None if o is None else struct.unpack_from("<Q", self.data, o)[0]

    def u32(self, v):
        return struct.unpack_from("<I", self.data, self.off(v))[0]

    def i32(self, v):
        return struct.unpack_from("<i", self.data, self.off(v))[0]


def main_closure(path):
    out = subprocess.run(["nm", path], capture_output=True, text=True).stdout
    for line in out.splitlines():
        p = line.split()
        if len(p) == 3 and p[2] == "ZCMain_main_closure":
            return int(p[0], 16)
    raise SystemExit("link-order: ZCMain_main_closure not found (stripped binary?)")


def gc_info_tables(img, root):
    """Addresses of the info tables a major GC reads: one per static closure
    reachable from the root through SRTs and constructor fields."""
    t0, t1 = img.text
    d0, d1 = img.rw
    seen = set()
    infos = set()
    work = []

    def evac(c):
        c &= ~7                                   # drop the pointer tag
        if not (d0 <= c < d1) or c in seen:
            return
        info = img.u64(c)
        if info is None or not (t0 <= info < t1):
            return
        seen.add(c)
        infos.add(info)
        # StgInfoTable sits just before the code: layout.ptrs, .nptrs, type, srt
        typ = img.u32(info - 8)
        srt = img.i32(info - 4)
        ptrs = img.u32(info - 16)
        if typ == THUNK_STATIC:
            if srt:
                work.append((c, info, srt, 0))
        elif typ == FUN_STATIC:
            if srt or ptrs:
                work.append((c, info, srt, ptrs))
        elif typ in CONSTR_WITH_PTRS:
            work.append((c, info, 0, ptrs))

    evac(root)
    while work:
        c, info, srt, ptrs = work.pop()
        if srt:
            evac(info + srt)
        for i in range(ptrs):
            v = img.u64(c + 8 + 8 * i)
            if v:
                evac(v)
    return infos, len(seen)


# ---------------------------------------------------------------------------
# Link map

def text_sections(map_path):
    """Input sections of the output .text: sorted (addr, size, name, object)."""
    out = []
    cur = None
    pend = None
    started = False
    one = re.compile(r"^ (\S+)\s+0x([0-9a-f]+)\s+0x([0-9a-f]+)\s+(\S.*)$")
    name_only = re.compile(r"^ (\S+)$")
    rest = re.compile(r"^\s+0x([0-9a-f]+)\s+0x([0-9a-f]+)\s+(\S.*)$")
    for line in open(map_path, errors="replace"):
        if not started:
            started = line.startswith("Linker script and memory map")
            continue
        if line.strip() and not line[0].isspace():
            cur = line.split()[0]
            pend = None
            continue
        if cur != ".text":
            continue
        m = one.match(line)
        if m:
            out.append((int(m.group(2), 16), int(m.group(3), 16), m.group(1), m.group(4).strip()))
            pend = None
            continue
        m = name_only.match(line.rstrip("\n"))
        if m:
            pend = m.group(1)
            continue
        m = rest.match(line)
        if m and pend:
            out.append((int(m.group(1), 16), int(m.group(2), 16), pend, m.group(3).strip()))
        pend = None
    return sorted(s for s in out if s[1] > 0 and s[2].startswith(".text"))


def pattern(sec):
    """The ordering-file line that selects exactly this input section."""
    _, _, name, obj = sec
    m = re.match(r"^.*/([^/]+\.a)\(([^)]+)\)$", obj)
    if m:
        return "*%s:%s(%s)" % (m.group(1), m.group(2), name)
    return "*%s(%s)" % ("/".join(obj.split("/")[-2:]), name)


# ---------------------------------------------------------------------------
# Profile: which text pages does a short editing session execute?

def present_pages(pid, lo, hi):
    """Page numbers in [lo, hi) that are resident in the process."""
    n = (hi - lo) // PAGE
    with open("/proc/%d/pagemap" % pid, "rb") as f:
        f.seek(lo // PAGE * 8)
        d = f.read(n * 8)
    return {lo // PAGE + i for i in range(len(d) // 8)
            if struct.unpack_from("<Q", d, i * 8)[0] >> 63}


def profile(binary, img):
    """Run the pass-1 binary (which madvises its text MADV_RANDOM, see the
    hook) from a cold page cache, so that neither read-around nor fault-around
    maps a page nobody touched. Returns (pages at first paint, pages after an
    editing burst), or None when the run cannot be trusted."""
    binary = os.path.abspath(binary)      # the child starts in its own $HOME
    fd = os.open(binary, os.O_RDONLY)
    try:
        os.fsync(fd)
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
    finally:
        os.close(fd)

    home = tempfile.mkdtemp(prefix="cmedit-link-profile-")
    ws = os.path.join(home, "ws")
    os.makedirs(os.path.join(ws, "sub"))
    marker = "LINKORDERPROFILE"
    with open(os.path.join(ws, "notes.txt"), "w") as f:
        f.write(marker + "\n" + "some words to move around in\n" * 60)
    with open(os.path.join(ws, "sub", "other.txt"), "w") as f:
        f.write("other\n")
    env = {"HOME": home, "TERM": "xterm-256color", "PATH": os.environ.get("PATH", ""),
           "XDG_CONFIG_HOME": os.path.join(home, ".config"),
           "XDG_CACHE_HOME": os.path.join(home, ".cache")}
    lo = img.text[0] & ~(PAGE - 1)
    hi = (img.text[1] + PAGE - 1) & ~(PAGE - 1)

    pid, master = pty.fork()
    if pid == 0:
        try:
            os.chdir(home)
            # A big nursery and no idle GC: a major collection before the
            # first-paint snapshot would count everything the collector reads
            # as "executed at startup" (-A1m, the shipped setting, has one).
            os.execve(binary, [binary, ws, os.path.join(ws, "notes.txt"),
                               "+RTS", "-A64m", "-I0", "-RTS"], env)
        finally:
            os._exit(127)
    try:
        fcntl.ioctl(master, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 960, 640))
        seen = b""

        def pump(secs, until=None):
            nonlocal seen
            end = time.monotonic() + secs
            while time.monotonic() < end:
                r, _, _ = select.select([master], [], [], 0.01)
                if r:
                    try:
                        chunk = os.read(master, 65536)
                    except OSError:
                        return False
                    if not chunk:
                        return False
                    seen = (seen + chunk)[-(1 << 20):]
                if until is not None and until in seen:
                    return True
            return until is None

        if not pump(20, marker.encode()):
            log("profile run never painted the file; ordering by GC reads only")
            return None
        paint = present_pages(pid, lo, hi)
        # Ordinary editing: move, type, find, undo, visit the explorer.
        keys = [b"\x1b[B", b"\x1b[B", b"\x1b[C", b"\x1b[C", b"\x1b[6~", b"\x1b[5~",
                b"hello ", b"world", b"\r", b"\x7f", b"\x1b[H", b"\x1b[F",
                b"\x06", b"words", b"\r", b"\x1b", b"\x1a", b"\x1a",
                b"\x02", b"\x1b[B", b"\x1b[A", b"\x1b[C", b"\x02",
                b"\x1b[1;2B", b"\x1b[1;2B", b"\x03", b"\x16"]
        for k in keys:
            os.write(master, k)
            pump(0.08)
        pump(1.5)
        after = present_pages(pid, lo, hi)
    finally:
        try:
            os.kill(pid, 9)
            os.waitpid(pid, 0)
        except OSError:
            pass
        os.close(master)
        shutil.rmtree(home, ignore_errors=True)

    total = (hi - lo) // PAGE
    # A warm cache (tmpfs, or DONTNEED refused) shows up as startup "touching"
    # a large share of the image; such a profile would mark everything hot.
    if len(paint) > total * 0.25:
        log("profile unusable (%d of %d text pages resident at first paint: page "
            "cache was not cold); ordering by GC reads only" % (len(paint), total))
        return None
    return paint, after


# ---------------------------------------------------------------------------

def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 3:
        raise SystemExit(__doc__)
    binary, map_path, out_path = args
    want_profile = "--no-profile" not in sys.argv

    img = Image(binary)
    secs = [s for s in text_sections(map_path) if HOOK_OBJECT not in s[3]]
    starts = [s[0] for s in secs]

    def section_at(addr):
        k = bisect.bisect_right(starts, addr) - 1
        if k >= 0 and secs[k][0] <= addr < secs[k][0] + secs[k][1]:
            return k
        return None

    infos, nclosures = gc_info_tables(img, main_closure(binary))
    gc = {k for k in (section_at(i - 8) for i in infos) if k is not None}
    gc_pages = {(i - 8) // PAGE for i in infos}
    log("%d static closures, %d info tables on %d pages, in %d sections (%.1f MiB)"
        % (nclosures, len(infos), len(gc_pages), len(gc),
           sum(secs[k][1] for k in gc) / 2**20))

    hot = set()
    prof = profile(binary, img) if want_profile else None
    if prof:
        paint, after = prof
        executed = paint | (after - gc_pages)
        for pg in executed:
            k = max(0, bisect.bisect_right(starts, pg * PAGE) - 1)
            while k < len(secs) and secs[k][0] < (pg + 1) * PAGE:
                if secs[k][0] + secs[k][1] > pg * PAGE:
                    hot.add(k)
                k += 1
        log("profile: %d pages at first paint, %d executed in all (%.1f MiB), "
            "%d sections" % (len(paint), len(executed), len(executed) / 256, len(hot)))

    size = lambda k: secs[k][1]
    order = ([k for k in sorted(hot) if k not in gc]
             + sorted((k for k in gc if k in hot), key=size, reverse=True)
             + sorted((k for k in gc if k not in hot), key=size))
    lines = []
    done = set()
    for k in order:
        p = pattern(secs[k])
        if p not in done:
            done.add(p)
            lines.append("    " + p)
    with open(out_path, "w") as f:
        f.write(".text : {\n" + "\n".join(lines) + "\n}\n")
    log("wrote %d patterns to %s" % (len(lines), out_path))


if __name__ == "__main__":
    main()
