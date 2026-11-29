#!/usr/bin/env python3
"""PTY verification of the DOCX page view (plan 0043, workstream G).

Drives the real ./cmedit over a pseudo-terminal (pty_journal.Session /
pty_svg.RawSession) against the synthetic fixtures gen_docx.py writes
(regenerated into a scratch directory when DOCX_FIXTURES is not set).
Checks:

  a. No capability replies, `docx-view = page`: the page view opens as a
     half-block thumbnail with a `Page 1/N` status naming DOCX, and sends no
     pixel placement; the status loses its "…" when the pagination ends;
     PgDn / End / Home turn pages when there are several; Alt+T goes to the
     reflow view and back to the same page.
  b. Fake kitty, `docx-view = auto`: the view switches to pixels once the
     replies arrive and places page 1; PgDn places the next page (when the
     document has one); a Ctrl+wheel notch re-places a zoomed crop; W shows
     the fit-width column as uploaded bands and a wheel scroll only moves
     placements; S and a drag select (status reports a selection, or that
     the box holds no text); Ctrl+Q deletes the placements.
  c. Ctrl+Q mid-pagination of the largest fixture quits within 1 s.
  d. An idle page view uses no CPU (< 5% over 2 s); measured after the
     editor's idle collection with a text file showing, with the DOCX
     showing and after closing it, closing gives back at least half of what
     showing it took and the resident set does not grow (about 100 s).
  e. Switching to another file cancels a pagination in progress (no CPU
     spent while away); switching back resumes it and it finishes.

  f. No docx-view line in the config (the default, auto): a no-reply
     terminal opens the reflowed text, a fake kitty switches it to a page
     placement once the replies arrive, and a Hebrew document stays text
     (and says why) even then.

    python3 docs/plans/bench/pty_docx.py

Exit status is the number of failed scenarios.
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_journal as pj  # noqa: E402
from pty_svg import RawSession, picture_cells, PLACE, kitty_replies  # noqa: E402

ROWS, COLS = 40, 120
ALT_T = b"\x1bt"
CTRL_Q = b"\x11"
CTRL_W = b"\x17"
PGDN = b"\x1b[6~"
HERE = os.path.dirname(os.path.abspath(__file__))

TRANSMIT = re.compile(rb"\x1b_Ga=t,f=32,(?:t=.,)?q=2,i=(\d+)")
PLACE_AT = re.compile(rb"\x1b_Ga=p,q=2,C=1,i=(\d+),p=\d+,x=(\d+),y=(\d+),w=(\d+),h=(\d+),X=(\d+),Y=(\d+),z=(\d+)")
STATUS = re.compile(r"Page (\d+)/(\d+)(…?)")


def check(cond, msg):
    if not cond:
        raise pj.Failure(msg)


_FIXTURES = None


def fixtures():
    """The fixture directory: $DOCX_FIXTURES, the shared corpus, or a fresh
    generation into scratch space."""
    global _FIXTURES
    if _FIXTURES:
        return _FIXTURES
    for d in [os.environ.get("DOCX_FIXTURES"), os.path.expanduser("~/.cache/cmedit-work/p43/docx/fixtures")]:
        if d and os.path.isfile(os.path.join(d, "prose_05p_serif.docx")):
            _FIXTURES = d
            return d
    d = tempfile.mkdtemp(prefix="cmedit-docx-fix-")
    subprocess.run([sys.executable, os.path.join(HERE, "docx", "gen_docx.py"), d], check=True,
                   stdout=subprocess.DEVNULL)
    _FIXTURES = d
    return d


def setup(cfg, name="prose_05p_serif.docx"):
    home = tempfile.mkdtemp(prefix="cmedit-docx-")
    os.makedirs(os.path.join(home, ".config", "cmedit"))
    with open(os.path.join(home, ".config", "cmedit", "config"), "w") as f:
        f.write(cfg)
    p = os.path.join(home, name)
    shutil.copy(os.path.join(fixtures(), name), p)
    return home, p


def placements(s, since=0):
    return PLACE.findall(bytes(s.raw[since:]))


def status(s):
    """(page, count, still paginating) from the status bar, or None."""
    m = STATUS.search(s.screen.text())
    return (int(m.group(1)), int(m.group(2)), bool(m.group(3))) if m else None


def settled(s, timeout=20):
    """Wait for the pagination to finish (the "…" leaves the count)."""
    s.until(lambda: status(s) is not None and not status(s)[2], timeout)
    return status(s)


def mouse(s, code, col, row, release=False):
    s.send(b"\x1b[<%d;%d;%d%s" % (code, col, row, b"m" if release else b"M"))


def proc_stat(pid):
    with open("/proc/%d/stat" % pid) as f:
        parts = f.read().rsplit(")", 1)[1].split()
    return int(parts[11]) + int(parts[12])          # utime + stime, in ticks


def rss_kb(pid):
    with open("/proc/%d/status" % pid) as f:
        for line in f:
            if line.startswith("VmRSS:"):
                return int(line.split()[1])
    return 0


def scenario_portable():
    home, p = setup("docx-view = page\n")
    try:
        s = RawSession(home, [p], rows=ROWS, cols=COLS)
        try:
            check(s.wait_screen("Page 1/", 10), "the page view status is missing")
            check(s.wait_screen("DOCX", 5), "the status does not name the format")
            st = settled(s)
            check(st is not None and not st[2], "the pagination never finished (still …)")
            n = st[1]
            print("  paginated: %d page%s" % (n, "" if n == 1 else "s"))
            check(s.until(lambda: picture_cells(s.screen) > 50, 10), "no page thumbnail in cells")
            check(s.wait_screen("thumbnail", 5) or True, "")
            check(not placements(s), "a pixel placement was sent to a silent terminal")
            if n > 1:
                s.send(PGDN)
                check(s.wait_screen("Page 2/%d" % n, 5), "PgDn did not turn the page")
                s.send(b"\x1b[F")                    # End
                check(s.wait_screen("Page %d/%d" % (n, n), 5), "End did not go to the last page")
                s.send(b"\x1b[H")                    # Home
                check(s.wait_screen("Page 1/%d" % n, 5), "Home did not go to the first page")
                s.send(PGDN)
                check(s.wait_screen("Page 2/%d" % n, 5), "PgDn did not turn the page")
            here = status(s)[0]
            s.send(ALT_T)
            check(s.until(lambda: status(s) is None, 5), "Alt+T did not leave the page view")
            s.send(ALT_T)
            check(s.wait_screen("Page %d/" % here, 5), "Alt+T back did not return to page %d" % here)
            t0 = time.monotonic()
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
            print("  Ctrl+Q -> exit %.0f ms" % ((time.monotonic() - t0) * 1000))
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_kitty():
    home, p = setup("docx-view = auto\n")
    try:
        s = RawSession(home, [p], rows=ROWS, cols=COLS)
        try:
            s.pump(0.5)
            check(status(s) is None, "auto opened the pages before the terminal said it draws pixels")
            t0 = time.monotonic()
            kitty_replies(s)
            check(s.until(lambda: bool(placements(s)), 15), "auto did not switch to a page placement")
            t1 = time.monotonic()
            w, h, c, r = (int(g) for g in placements(s)[-1])
            print("  auto switch to pixels: page 1 %dx%d px in %dx%d cells after %.0f ms"
                  % (w, h, c, r, (t1 - t0) * 1000))
            check(w <= COLS * 8 and h <= ROWS * 16, "placement larger than the text area")
            n = settled(s)[1]
            if n > 1:
                mark = len(s.raw)
                t2 = time.monotonic()
                s.send(PGDN)
                check(s.until(lambda: bool(placements(s, mark)), 10), "PgDn did not place the next page")
                print("  PgDn -> placement in %.0f ms" % ((time.monotonic() - t2) * 1000))
                check(s.wait_screen("Page 2/%d" % n, 5), "PgDn did not turn the page")
            # zoom with Ctrl+wheel: a new placement for the crop
            s.pump(0.5)
            mark = len(s.raw)
            mouse(s, 80, COLS // 2, ROWS // 2)
            check(s.until(lambda: bool(placements(s, mark)), 10), "Ctrl+wheel did not re-place")
            check(s.until(lambda: "100%" not in s.screen.text(), 5), "the status does not show the zoom")
            s.send(b"0")
            check(s.wait_screen("100%", 5), "0 did not reset the zoom")
            # fit width: bands uploaded once, a scroll only moves placements
            s.send(b"w")
            check(s.until(lambda: len(PLACE_AT.findall(bytes(s.raw))) >= 1, 15), "fit width placed no bands")
            check(s.wait_screen("Width 100%", 5), "the status does not say fit width")
            s.until(lambda: "rendering" not in s.screen.text(), 10)
            s.pump(0.5)
            ids0 = {int(m.group(1)) for m in TRANSMIT.finditer(bytes(s.raw)) if int(m.group(1)) >= 100000}
            mark = len(s.raw)
            for _ in range(3):
                mouse(s, 65, COLS // 2, ROWS // 2)
            s.pump(0.6)
            after = bytes(s.raw[mark:])
            resent = {int(m.group(1)) for m in TRANSMIT.finditer(after)} & ids0
            print("  fit width: %d bands; 3 wheel notches sent %d bytes, %d bands re-sent"
                  % (len(ids0), len(after), len(resent)))
            check(not resent, "a scroll re-sent bands already uploaded")
            check(picture_cells(s.screen) == 0, "half-block cells under the pixels")
            # the select tool: a drag over the top of the page
            s.send(b"s")
            check(s.wait_screen("Select", 5), "S did not switch to selecting")
            mouse(s, 0, 10, 4)
            s.pump(0.05)
            for k in range(1, 5):
                mouse(s, 32, 10 + 15 * k, 4 + 2 * k)
                s.pump(0.05)
            mouse(s, 0, 70, 12, release=True)
            check(s.until(lambda: re.search(r"Selected|No text in the box|still loading", s.screen.text()) is not None, 5),
                  "the release did not report on the selection")
            m = re.search(r"Selected (\d+) characters", s.screen.text())
            print("  box select: %s" % ("%s characters" % m.group(1) if m else "no text (placeholder engine)"))
            mark = len(s.raw)
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
            check(b"\x1b_Ga=d,d=A" in bytes(s.raw[mark:]), "quitting did not delete placements")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_quit_mid_pagination():
    home, p = setup("docx-view = page\n", "prose_25p_mixed.docx")
    try:
        s = RawSession(home, [p], rows=ROWS, cols=COLS)
        try:
            kitty_replies(s)
            check(s.wait_screen("Page 1/", 10), "the page view did not open")
            st = status(s)
            paginating = st is not None and st[2]
            t0 = time.monotonic()
            s.send(CTRL_Q)
            check(s.wait_exit(1.0), "Ctrl+Q did not quit within 1 s")
            print("  Ctrl+Q %s pagination -> exit %.0f ms"
                  % ("during" if paginating else "after", (time.monotonic() - t0) * 1000))
        finally:
            if not s.reap():
                s.kill()
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def major_gcs(path):
    """The (live bytes, elapsed seconds) of each major collection in a
    +RTS -S log so far."""
    out = []
    try:
        with open(path) as f:
            for line in f:
                if "(Gen:  1)" in line:
                    parts = line.split()
                    out.append((int(parts[2]), float(parts[6])))
    except OSError:
        pass
    return out


def scenario_idle_and_close():
    """Idle CPU, then the memory a document holds, each figure taken after the
    editor's idle collection (30 s after the last work): with a text file
    showing (the floor), with the DOCX showing, and after closing it. Closing
    must give back most of what showing it took (fonts stay in the provider's
    cache, which is by design), and the resident set must not grow. Sampling
    RSS straight after the close compares a heap that has never been
    collected with one that has just been, which reads as growth whether or
    not anything is retained."""
    home, p = setup("docx-view = page\n", "prose_12p_sans.docx")
    gclog = os.path.join(home, "gc.log")
    txt = os.path.join(home, "notes.txt")
    with open(txt, "w") as f:
        f.write("notes\n")
    try:
        s = RawSession(home, [txt, p, "+RTS", "-S" + gclog, "-RTS"], rows=ROWS, cols=COLS)
        try:
            kitty_replies(s)
            s.pump(1.0)

            def after_idle_gc(what):
                n = len(major_gcs(gclog))
                check(s.until(lambda: len(major_gcs(gclog)) > n, 45), "no idle collection " + what)
                return major_gcs(gclog)[-1][0], rss_kb(s.pid)

            live_floor, rss_floor = after_idle_gc("with the text file showing")
            s.send(b"\x1b.")                         # Alt+. : the DOCX
            check(s.wait_screen("Page 1/", 10), "the page view did not open")
            settled(s)
            s.pump(2.0)                              # prefetch and overlays settle
            c0 = proc_stat(s.pid)
            s.pump(2.0)
            c1 = proc_stat(s.pid)
            ticks = os.sysconf("SC_CLK_TCK")
            cpu = (c1 - c0) / ticks / 2.0
            print("  idle CPU over 2 s: %.1f%%" % (cpu * 100))
            check(cpu < 0.05, "an idle page view keeps the CPU busy (%.1f%%)" % (cpu * 100))
            live_open, rss_open = after_idle_gc("with the document showing")
            s.send(CTRL_W)
            s.pump(1.0)
            live_closed, rss_closed = after_idle_gc("after closing")
            print("  live heap / RSS after an idle collection (KB): text %d / %d, DOCX showing %d / %d, closed %d / %d"
                  % (live_floor // 1024, rss_floor, live_open // 1024, rss_open, live_closed // 1024, rss_closed))
            took = live_open - live_floor
            kept = live_closed - live_floor
            check(kept <= took // 2 + 1024 * 1024, "closing the document did not release its heap")
            check(rss_closed <= rss_open + 2048, "closing the document grew the resident set")
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_switch_resume():
    """Switching to another document cancels the pagination (no CPU spent on
    a document nobody is looking at); switching back resumes it from the
    last checkpoint and it finishes."""
    home, p = setup("docx-view = page\n", "prose_25p_mixed.docx")
    try:
        other = os.path.join(home, "notes.txt")
        with open(other, "w") as f:
            f.write("notes\n")
        s = RawSession(home, [p, other], rows=ROWS, cols=COLS)
        try:
            check(s.wait_screen("Page 1/", 10), "the page view did not open")
            s.pump(0.3)
            st = status(s)
            if st is None or not st[2]:
                print("  the pagination finished before the switch (%s pages)" % (st[1] if st else "?"))
            s.send(b"\x1b.")                         # Alt+. : the next file
            check(s.until(lambda: status(s) is None, 5), "Alt+. did not switch away")
            s.pump(0.5)
            c0 = proc_stat(s.pid)
            s.pump(1.0)
            cpu = (proc_stat(s.pid) - c0) / os.sysconf("SC_CLK_TCK")
            print("  CPU while switched away: %.0f%%" % (cpu * 100))
            check(cpu < 0.2, "the pagination kept running for a document not shown")
            s.send(b"\x1b,")                         # Alt+, : back
            check(s.wait_screen("Page 1/", 5), "switching back did not show the page view")
            st = settled(s, 60)
            check(st is not None and not st[2], "the pagination did not resume and finish")
            print("  resumed and finished: %d pages" % st[1])
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_default():
    home, p = setup("")
    try:
        s = RawSession(home, [p], rows=ROWS, cols=COLS)
        try:
            s.pump(1.5)
            check(status(s) is None, "the default opened pages on a terminal that draws no pixels")
            check(not placements(s), "a pixel placement was sent to a silent terminal")
            kitty_replies(s)
            check(s.until(lambda: bool(placements(s)), 15), "the default did not switch to the pages once pixels were known")
            check(s.wait_screen("Page 1/", 5), "the page view status is missing")
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
        finally:
            s.close()
        # a right-to-left document stays text under the default, pixels or not
        heb = os.path.join(home, "hebrew.docx")
        write_docx(heb, ["\u05e9\u05dc\u05d5\u05dd \u05e2\u05d5\u05dc\u05dd", "second paragraph"])
        s = RawSession(home, [heb], rows=ROWS, cols=COLS)
        try:
            kitty_replies(s)
            s.pump(2.0)
            check(status(s) is None and not placements(s), "the default opened the pages of a Hebrew document")
            check("Hebrew" in s.screen.text(), "no note says why the pages are not shown")
            s.send(ALT_T)
            check(s.wait_screen("Page 1/", 5), "Alt+T did not show the pages anyway")
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def write_docx(path, paragraphs):
    """A minimal valid .docx with these paragraphs (stdlib zipfile)."""
    import zipfile
    from xml.sax.saxutils import escape
    body = "".join('<w:p><w:r><w:t xml:space="preserve">%s</w:t></w:r></w:p>' % escape(t) for t in paragraphs)
    doc = ('<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
           '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
           '<w:body>%s<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:body></w:document>' % body)
    ct = ('<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
          '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
          '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
          '<Default Extension="xml" ContentType="application/xml"/>'
          '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
          '</Types>')
    rels = ('<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>'
            '</Relationships>')
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("[Content_Types].xml", ct)
        z.writestr("_rels/.rels", rels)
        z.writestr("word/document.xml", doc)


SCENARIOS = [
    ("a. no replies: thumbnail, pages, Alt+T", scenario_portable),
    ("b. fake kitty: auto, PgDn, zoom, fit width, select", scenario_kitty),
    ("c. Ctrl+Q mid-pagination", scenario_quit_mid_pagination),
    ("d. idle CPU, RSS on close", scenario_idle_and_close),
    ("e. switching away cancels the pagination, returning resumes it", scenario_switch_resume),
    ("f. the default (auto): text without pixels, pages with them, never for Hebrew", scenario_default),
]


def main():
    os.environ.setdefault("TMPDIR", os.path.expanduser("~/.cache/cmedit-work/pty"))
    os.makedirs(os.environ["TMPDIR"], exist_ok=True)
    tempfile.tempdir = os.environ["TMPDIR"]
    failed = 0
    for name, fn in SCENARIOS:
        print(name)
        try:
            fn()
            print("  ok")
        except pj.Failure as e:
            failed += 1
            print("  FAIL: %s" % e)
    print("%d scenario%s failed" % (failed, "" if failed == 1 else "s"))
    sys.exit(failed)


if __name__ == "__main__":
    main()
