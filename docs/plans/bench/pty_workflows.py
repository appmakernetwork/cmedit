"""Cross-feature PTY regressions. Run after make, or set CMEDIT_BIN.
Pass --bench for end-to-end switch latency and Linux RSS samples.
All files, including the editor's home and config, are disposable.
"""
import argparse
import os
from pathlib import Path
import tempfile
from time import monotonic

import pty_journal as pj

pj.BINARY = os.path.abspath(os.environ.get("CMEDIT_BIN", pj.BINARY))
BACK, FORWARD = b"\x1b[1;3D", b"\x1b[1;3C"
F4, F6, F7, F11 = b"\x1bOS", b"\x1b[17~", b"\x1b[18~", b"\x1b[23~"


def wait(s, predicate):
    deadline = monotonic() + 10
    while not predicate(s.screen.text()):
        if monotonic() > deadline or s.reap():
            raise AssertionError(s.screen.text())
        s.pump()


def send(s, data, expected):
    s.send(data)
    wait(s, lambda text: expected in text)


def tables(s, home):
    send(s, b"\x1b[B", "Cell A2")
    send(s, b"Jane\r", "Jane")
    send(s, b"\x1b.", "[2/2] b.txt")
    send(s, BACK, "Cell A2")
    send(s, FORWARD, "[2/2] b.txt")
    send(s, F4 + b"Jane\r", "1 result in 1 file")
    send(s, b"\x10", "Go to File")
    s.send(b"\x1b")
    wait(s, lambda t: "Go to File" not in t and "1 result in 1 file" in t)
    send(s, F11, "Cell A2")
    send(s, F7, "1 result in 1 file")
    s.send(b"\x1b")
    wait(s, lambda t: "SEARCH" not in t)
    send(s, b"\x1b[9;5u", "Switch Documents")
    send(s, b"b.txt\r", "[2/2] b.txt")
    send(s, b"X", "Xbravo")
    send(s, b"\x10>save all\r", "Save 2 files")
    send(s, b"\r", "Saved 2 files")
    s.send(b"\x11")
    assert s.wait_exit() and s.status == 0
    assert (home / "a.csv").read_bytes() == b"name,age\nJane,23\n"
    assert (home / "b.txt").read_bytes() == b"Xbravo\n"


def replace(s, home):
    send(s, F4 + b"cats\r", "2 results in 2 files")
    send(s, b"\x7f", "Search changed")
    send(s, F6 + b"FOX\x1br", "Finish a fresh search")
    assert "SEARCH" in s.screen.text()
    s.send(b"\x1b")
    wait(s, lambda t: "SEARCH" not in t and "cat cats" in t)
    s.send(b"\x11")
    assert s.wait_exit() and s.status == 0


def bulk(s, home):
    send(s, b"\x1b[BJane\r", "Jane")
    for i in range(2, 10):
        send(s, b"\x1b" + str(i).encode() + b"X", "Xitem%d" % i)
    send(s, b"\x11", "9 files have unsaved changes")
    s.send(b"\r")
    assert s.wait_exit() and s.status == 0
    assert (home / "a.csv").read_bytes() == b"name,age\nJane,23\n"
    for i in range(2, 10):
        assert (home / f"item{i}.txt").read_bytes() == b"Xitem%d\n" % i


def wait_page(s, page):
    # A single frame may span several reads and show multiple pages.
    # Require both the top row and the page counter on the same screen.
    def landed(text):
        rows = text.splitlines()
        return (len(rows) >= 3 and f"This is page {page} of" in rows[1]
                and f"Page {page} of" in rows[-2] and "PDF" in rows[-2])
    wait(s, landed)


def readers(s, home):
    s.send(b"\x1b2")
    wait_page(s, 1)
    s.send(b"]")
    wait_page(s, 2)
    send(s, b"\x1b3", "[3/3] note.txt")
    s.send(BACK)
    wait_page(s, 2)
    send(s, FORWARD, "[3/3] note.txt")


def reader_restart():
    """Round trip a bookmark and a separate last position across processes."""
    from pty_pdf import make_pdf
    with tempfile.TemporaryDirectory() as home:
        Path(home, "book.pdf").write_bytes(make_pdf(5))
        for attempt in range(2):
            s = pj.Session(home, ["book.pdf"])
            try:
                if attempt == 0:
                    wait_page(s, 1)
                    s.send(b"]")
                    wait_page(s, 2)
                    send(s, b"\x1bOQ", "Bookmark added")
                    s.send(b"]")
                    wait_page(s, 3)
                else:
                    wait_page(s, 3)
                    s.send(b"\x1b[1;2Q")
                    wait_page(s, 2)
                    s.send(BACK)
                    wait_page(s, 3)
                s.send(b"\x11")
                assert s.wait_exit() and s.status == 0
            finally:
                s.close()
    print("passed reader restart")


def other_readers():
    """A bookmark survives a restart independently of the last scroll."""
    from pty_docx import write_docx
    from PIL import Image
    import zipfile

    with tempfile.TemporaryDirectory() as h:
        root = Path(h)
        lines = ["Line %04d" % i for i in range(150)]
        write_docx(root / "book.docx", lines)
        (root / "book.rtf").write_text(r"{\rtf1\ansi " + r"\par ".join(lines) + "}")
        with zipfile.ZipFile(root / "book.epub", "w") as book:
            book.writestr("mimetype", "application/epub+zip")
            book.writestr("META-INF/container.xml",
                          '<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>')
            book.writestr("book.opf", '<package><manifest><item id="ch" href="c.xhtml" '
                          'media-type="application/xhtml+xml"/></manifest>'
                          '<spine><itemref idref="ch"/></spine></package>')
            book.writestr("c.xhtml", "<html><body>" + "".join(f"<p>{line}</p>" for line in lines)
                          + "</body></html>")
        for name in ["book.rtf", "book.docx", "book.epub"]:
            for attempt in range(2):
                s = pj.Session(h, [name])
                try:
                    if attempt == 0:
                        wait(s, lambda t: "Line 0000" in t and "Ln 1 of" in t)
                        send(s, b"\x1b[6~", "Ln 38 of")
                        send(s, b"\x1bOQ", "Bookmark added")
                        send(s, b"\x1b[6~", "Ln 75 of")
                    else:
                        wait(s, lambda t: "Ln 75 of" in t)
                        send(s, b"\x1b[1;2Q", "Ln 38 of")
                    s.send(b"\x11")
                    assert s.wait_exit() and s.status == 0
                finally:
                    s.close()

        Image.new("RGB", (200, 600), "red").save(root / "tall.png")
        for attempt in range(2):
            s = pj.Session(h, ["tall.png"])
            try:
                wait(s, lambda t: "IMAGE/colour" in t)
                if attempt == 0:
                    send(s, b"w", "▀" * 90)
                    send(s, b"\x1bOQ", "Bookmark added")
                    s.send(b"0")
                    wait(s, lambda t: "▀" * 90 not in t)
                else:
                    send(s, b"\x1b[1;2Q", "▀" * 90)
                    s.send(b"0")
                    wait(s, lambda t: "▀" * 90 not in t)
                s.send(b"\x11")
                assert s.wait_exit() and s.status == 0
            finally:
                s.close()
    print("passed RTF, DOCX, EPUB and image bookmarks")


def paged_restart():
    """Generate a 101 MiB text file in 1 MiB chunks, only in benchmark mode."""
    with tempfile.TemporaryDirectory() as h:
        block = (b"entry " + b"x" * 1017 + b"\n") * 1024
        with Path(h, "large.log").open("wb") as f:
            for _ in range(101):
                f.write(block)
        for attempt in range(2):
            s = pj.Session(h, ["large.log"])
            try:
                wait(s, lambda t: "PAGED" in t)
                if attempt == 0:
                    send(s, b"\x1b[1;2B", "Ln 2 of")
                    send(s, b"\x1bOQ", "Bookmark added")
                    send(s, b"\x1b[1;5F", "Ln 103424 of")
                else:
                    wait(s, lambda t: "Ln 103424 of" in t)
                    send(s, b"\x1b[1;2Q", "Ln 2 of")
                s.send(b"\x11")
                assert s.wait_exit() and s.status == 0
            finally:
                s.close()
    print("passed paged restart")


def save_race(s, home):
    """Queue a newer edit in the same input batch as Save All confirmation."""
    send(s, b"X", "Xbravo")
    send(s, b"\x1b2Y", "Ysecond")
    send(s, b"\x10>save all\r", "Save 2 files")
    send(s, b"\rZ", "YZsecond")
    wait(s, lambda text: "Newer edits" in text)
    assert (home / "two.txt").read_bytes() == b"Ysecond\n"
    s.send(b"\x13")
    wait(s, lambda t: "Newer edits" not in t and "Saved " in t)
    assert (home / "two.txt").read_bytes() == b"YZsecond\n"


def folder():
    import pty_folderview as f
    with tempfile.TemporaryDirectory() as h:
        s = f.fo_start(h, f.fo_folder(h))
        try:
            f.key(s, b"/inn\x10", .4)
            assert f.has(s, "Go to File")
            f.key(s, b"\x1b", .3)
            assert s.until(lambda: f.has(s, "inner.txt") and not f.has(s, "searching…"), 10)
        finally:
            s.close()


def save_bench(s, home):
    """Time confirmation to acknowledgement, then check all eight files."""
    for i in range(1, 9):
        send(s, b"\x1b" + str(i).encode() + b"X", "Xitem%d" % i)
    send(s, b"\x10>save all\r", "Save 8 files")
    start = monotonic()
    send(s, b"\r", "Saved 8 files")
    elapsed = (monotonic() - start) * 1000
    print("save eight 1 MiB documents %.2f ms" % elapsed)
    for i in range(1, 9):
        assert (home / f"item{i}.txt").read_bytes() == b"Xitem%d\n" % i + b"body0123456789!\n" * 65536
    return {"save_8_mib_ms": elapsed}


def terminal_search():
    """Exercise the search panel with a live, scrolling terminal below it."""
    import pty_term as term
    with tempfile.TemporaryDirectory() as h:
        Path(h, "one.txt").write_text("needle\n" * 500)
        s = term.session(h)
        try:
            wait(s, lambda t: "Quit" in t)
            send(s, term.TOGGLE, term.PROMPT.strip())
            s.send(b"i=0; while [ $i -lt 80 ]; do echo tick-$i; i=$((i+1)); sleep .02; done\r")
            wait(s, lambda t: "tick-1" in t)
            s.send(term.TOGGLE)
            start = monotonic()
            send(s, F4 + b"needle\r", "500 results in 1 file")
            elapsed = (monotonic() - start) * 1000
            print("search during terminal output %.2f ms" % elapsed)
            wait(s, lambda t: "tick-79" in t and "500 results" in t)
            s.send(b"\x1b")
            wait(s, lambda t: "SEARCH" not in t)
            s.send(b"\x11")
            assert s.wait_exit()
            return {"terminal_search_ms": elapsed}
        finally:
            s.close()


def bench(s, home):
    def rss():
        status = Path(f"/proc/{s.pid}/status")
        if status.exists():
            return next(x for x in status.read_text().splitlines() if x.startswith("VmRSS"))
        return "RSS unavailable"

    metrics = {}
    print("initial", rss())
    for _ in range(20):
        send(s, b"\x10", "Go to File")
        s.send(b"\x1b")
        wait(s, lambda t: "Go to File" not in t)
    print("after 20 picker cancellations", rss())
    for name, keys, count in [("cycle 100 documents", b"\x1b.", 300),
                              ("last document", b"\x1b0", 100)]:
        samples = []
        for _ in range(count):
            old = s.screen.text().splitlines()[-2].split()[0]
            start = monotonic()
            s.send(keys)
            wait(s, lambda t: old not in t.splitlines()[-2] and "/100]" in t.splitlines()[-2])
            samples.append((monotonic() - start) * 1000)
        samples.sort()
        prefix = "cycle" if name.startswith("cycle") else "last"
        for key, index in [("p50", count//2), ("p95", count*95//100), ("max", -1)]:
            metrics[f"{prefix}_{key}_ms"] = samples[index]
        print(name, "p50 %.2f p95 %.2f max %.2f ms" %
              (samples[count//2], samples[count*95//100], samples[-1]), rss())
    if rss().startswith("VmRSS"):
        metrics["switch_rss_kib"] = int(rss().split()[1])
    return metrics


def run(scenario, files):
    with tempfile.TemporaryDirectory() as h:
        home = Path(h)
        for name, content in files.items():
            (home / name).write_bytes(content)
        s = pj.Session(h, list(files))
        try:
            wait(s, lambda t: f"[1/{len(files)}]" in t)
            metrics = scenario(s, home)
        finally:
            s.close()
        print("passed", scenario.__name__)
        return metrics


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--bench", action="store_true")
    args = parser.parse_args()
    run(tables, {"a.csv": b"name,age\nBen,23\n", "b.txt": b"bravo\n"})
    run(replace, {"a.txt": b"cat cats\n", "b.txt": b"cats dogs\n", "c.txt": b"cat dog\n"})
    run(bulk, {"a.csv": b"name,age\nBen,23\n",
               **{f"item{i}.txt": b"item%d\n" % i for i in range(2, 10)}})
    from pty_pdf import make_pdf
    run(readers, {"a.csv": b"x,y\n1,2\n", "book.pdf": make_pdf(4), "note.txt": b"body\n"})
    reader_restart()
    other_readers()
    run(save_race, {"one.txt": b"bravo\n", "two.txt": b"second\n"})
    folder()
    print("passed folder")
    if args.bench:
        paged_restart()
        terminal_search()
        run(save_bench, {f"item{i}.txt": b"item%d\n" % i + b"body0123456789!\n" * 65536
                         for i in range(1, 9)})
        run(bench, {"a.csv": b"x,y\n1,2\n", "book.pdf": make_pdf(4),
                    **{f"note{i}.txt": b"body\n" for i in range(98)}})
