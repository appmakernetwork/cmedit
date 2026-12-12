"""Plan 0050, section 4a: does the folder view stay responsive while it
makes document thumbnails?

  python3 docs/plans/bench/pty_docthumbs_bench.py FILE [N] [sixel]

Makes a scratch folder (under ~/.cache/cmedit-work) holding N (default 200)
hard links to FILE (a PDF, say: each link is its own path, so each gets its
own thumbnail, at no disk cost), opens it in ./cmedit on a kitty (or sixel)
terminal and, while thumbnails are being made, presses Right 60 times,
measuring for each the time until the status bar's position moves. Prints
the latency distribution and how many thumbnails had been uploaded. The
scratch folder is removed afterwards; FILE is only read.
"""

import os
import re
import shutil
import statistics
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_imageedit as ie  # noqa: E402
import pty_folderview as fv  # noqa: E402

POS = re.compile(r"(\d+)/(\d+)\s+FOLDER")


def position(s):
    m = POS.search("".join(s.screen.grid[ie.ROWS - 2]))
    return int(m.group(1)) if m else None


def main():
    src = os.path.abspath(sys.argv[1])
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 200
    reply = ie.SIXEL_REPLY if "sixel" in sys.argv[3:] else ie.KITTY_REPLY
    measure(src, n, reply)
    return 0


def measure(src, n, reply=ie.KITTY_REPLY):
    os.makedirs(fv.WORK, exist_ok=True)
    home = tempfile.mkdtemp(prefix="cmedit-docthumbs-", dir=fv.WORK)
    s = None
    try:
        d = os.path.join(home, "many")
        os.makedirs(d)
        ext = os.path.splitext(src)[1]
        for i in range(n):
            dst = os.path.join(d, "doc%03d%s" % (i, ext))
            try:
                os.link(src, dst)
            except OSError:
                shutil.copyfile(src, dst)
        s = fv.run_session(home, [d], reply)
        if not s.until(lambda: position(s) is not None, 20):
            raise RuntimeError("the folder view never showed")
        s.pump(0.3)
        lat = []
        for _ in range(60):
            before = position(s)
            t0 = time.monotonic()
            s.send(b"\x1b[C")
            while time.monotonic() - t0 < 5:
                # Read one chunk. A timed pump waits another 20 ms for quiet.
                s.pump()
                if position(s) != before:
                    break
            if position(s) == before:
                raise RuntimeError("selection failed to move")
            lat.append((time.monotonic() - t0) * 1000)
            s.pump(0.08)
        ups = len(set(fv.uploads(s))) if reply is ie.KITTY_REPLY else len(fv.SIXEL.findall(s.raw))
        lat.sort()
        print("keys: %d, latency ms: median %.1f, p90 %.1f, max %.1f; pictures sent so far: %d"
              % (len(lat), statistics.median(lat), lat[int(len(lat) * 0.9) - 1], lat[-1], ups))
        return {"folder_p50_ms": statistics.median(lat), "folder_p95_ms": lat[56],
                "folder_max_ms": lat[-1]}
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
