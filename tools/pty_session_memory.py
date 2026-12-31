#!/usr/bin/env python3
"""Linux real-PTY checks for memory left behind in a still-running editor."""

import argparse
from contextlib import contextmanager
import fcntl
import hashlib
import os
from pathlib import Path
import platform
import random
import re
import select
import shutil
import signal
import struct
import sys
import tempfile
import termios
import time

from compare import measure_key, workloads
from format_bench import ROOT, digest, environment
import pty_session as pty

MEMO = "The small memo is still open."
LOG = "eight-mib.log"


def snapshot(child):
    """Per-process pages, including private anonymous memory after a close."""
    proc = Path("/proc") / str(child.pid)
    try:
        rollup = (proc / "smaps_rollup").read_text()
    except (FileNotFoundError, PermissionError):
        rollup = ""
    status = (proc / "status").read_text()
    fields = {line.split(":")[0]: int(line.split()[1])
              for line in (rollup + status).splitlines() if line.endswith(" kB")}
    return dict(anon=fields.get("Anonymous", fields["RssAnon"]),
                rss=fields.get("Rss", fields["VmRSS"]),
                virtual=fields["VmSize"], peak=fields["VmHWM"], virtual_peak=fields["VmPeak"])


def settle(child):
    # Cleanup follows the terminal write. Don't charge this to a frame time.
    child.pump(.05)
    return snapshot(child)


@contextmanager
def session(work, editor, source=None, *, graphics=False, limit=0, flags=(),
            grid=(120, 40), compressed=True, sixel=False, config=None):
    with tempfile.TemporaryDirectory(dir=work) as home:
        root = Path(home)
        (root / "memo.txt").write_text(MEMO + "\n")
        if config is not None:
            settings = root / ".config/cmedit/config"
            settings.parent.mkdir(parents=True)
            settings.write_text(config)
        if source:
            shutil.copyfile(source, root / source.name)
        args = [*flags, "memo.txt"]
        if limit:
            args = [f"--as={limit << 20}", "--core=0:0", "--", str(editor), *args]
            editor = Path(shutil.which("prlimit"))
        pty.BINARY = str(editor)
        child = pty.Session(home, args, cols=grid[0], rows=grid[1], cell=(8, 16))
        try:
            if not child.wait_screen(MEMO, 6):
                raise ValueError("missing initial memo")
            if sixel:
                child.send(b"\x1b[?62;4;22c\x1b[6;16;8t")
            elif graphics:
                from page_bench import REPLY
                child.send(REPLY + (b"\x1b_Gi=33;OK\x1b\\" if compressed else b""))
                if source.name == "anim.gif":
                    child.send(b"\x1bP>|kitty(0.39.1)\x1b\\")
            yield child, root
            child.send(pty.CTRL_Q)
            if not child.wait_exit(6) or child.status:
                raise ValueError("unclean exit")
            if source and digest(root / source.name) != digest(source):
                raise ValueError(f"changed {source.name}")
        finally:
            child.close()


def text_frame(child):
    body = "\n".join(child.screen.text().splitlines()[1:-2])
    return hashlib.sha256(body.encode()).hexdigest()


def kitty_frame(name, data, bounds):
    import image_open
    frame = image_open.payload(data, bounds=bounds)["rgba_sha256"]
    if name == "anim.gif":
        # Kitty's first frame has a display header. The following
        # 23 frames use the same pixel format with an append header.
        chunks = data.split(b"\x1b_Ga=f,i=1,f=32,")[1:]
        if len(chunks) != 23 or b"\x1b_Ga=a,i=1,q=2,s=3,v=1" not in data:
            raise ValueError("missing animation frames or playback command")
        frames = [frame] + [image_open.payload(image_open.KITTY + b"f=32," + chunk)["rgba_sha256"]
                            for chunk in chunks]
        frame = hashlib.sha256("".join(frames).encode()).hexdigest()
    return frame


def open_file(child, name, marker, *, compressed=True, sixel=False):
    """Check visible text, decoded Kitty pixels or all Sixel bytes after timing."""
    keys = b"\x0f\x0c" + name.encode() + b"\r"
    if marker:
        ms = measure_key(child, keys, lambda s: s.has("[2/2]") and s.has(name) and s.has(marker))
        frame = text_frame(child)
        wire = None
    elif sixel:
        import image_open
        start = time.perf_counter_ns()
        child.send(keys)
        end, data = image_open.receive(child, True, False, sixel=True)
        ms = (end - start) / 1e6
        first = data.index(image_open.SIXEL)
        last = data.index(image_open.END, first) + len(image_open.END)
        frame = hashlib.sha256(data[first:last]).hexdigest()
        wire = len(data)
        child.screen.feed(data[:first] + data[last:])
    else:
        import image_open
        start = time.perf_counter_ns()
        child.send(keys)
        end, data = image_open.receive(child, True, True, compressed, limit=24 << 20)
        if not compressed and b",o=z," in data:
            raise ValueError("unnegotiated Kitty compression")
        ms = (end - start) / 1e6
        bounds = child.screen.cols * 8, child.screen.rows * 16
        frame = kitty_frame(name, data, bounds)
        wire = len(data)
        child.screen.feed(re.sub(rb"\x1b_G[^\x1b]*\x1b\\", b"", data))
    if child.screen.has(MEMO):
        raise ValueError(f"stale memo after opening {name}")
    return ms, frame, wire


def close_file(child):
    return measure_key(child, b"\x17", lambda s: s.has(MEMO) and not s.has("[2/2]"))


def cycles(work, editor, source, marker, repeats, limit=0, *, grid=(120, 40), compressed=True,
           sixel=False, batched=False):
    with session(work, editor, source, graphics=not marker, limit=limit,
                 grid=grid, compressed=compressed, sixel=sixel) as (child, _):
        result = dict(initial=settle(child), rows=[])
        for _ in range(repeats):
            ms, frame, wire = open_file(child, source.name, marker, compressed=compressed, sixel=sixel)
            opened = snapshot(child)
            if batched:
                measure_key(child, b"\x1b1", lambda s: s.has(MEMO) and s.has("[1/2]"))
                # Switch back and close in one terminal write. There may be
                # no intervening frame showing the tab that gets closed.
                close = measure_key(child, b"\x1b2\x17",
                                    lambda s: s.has(MEMO) and not s.has("[1/2]"))
            else:
                close = close_file(child)
            result["rows"].append(dict(open_ms=ms, close_ms=close, frame=frame, wire=wire,
                                       opened=opened, closed=settle(child)))
    if len({r["frame"] for r in result["rows"]}) != 1:
        raise ValueError(f"inconsistent frames for {source.name}")
    return result


def resize(child, rows, cols):
    child.screen = pty.Screen(rows, cols)
    fcntl.ioctl(child.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, cols * 8, rows * 16))
    if not child.wait_screen(MEMO, 6):
        raise ValueError("missing memo after resize")


def actions(work, editor, log, limit=0):
    with session(work, editor, log, limit=limit) as (child, _):
        data = dict(initial=settle(child))
        open_file(child, log.name, "BENCHMARK")
        data["log"] = settle(child)
        measure_key(child, b"\x01\x06", lambda s: s.has("Find:"))
        data["field"] = settle(child)
        measure_key(child, b"\r", lambda s: s.has("Find term exceeds 1 MiB"))
        data["rejected"] = settle(child)
        close_file(child)
        data["closed"] = settle(child)
    with session(work, editor, limit=limit) as (child, _):
        data["small"] = settle(child)
        resize(child, 180, 480)
        measure_key(child, b"\x1b[C", lambda s: s.has("Col 2"))
        data["large"] = settle(child)
        resize(child, 40, 120)
        data["resized"] = settle(child)
    return data


def replace_selection(work, editor, log, all_matches, limit=0):
    with session(work, editor, log, flags=("--no-journal",), limit=limit) as (child, _):
        settle(child)
        open_file(child, log.name, "BENCHMARK")
        measure_key(child, b"\x01\x12", lambda s: s.has("Replace:"))
        measure_key(child, b"\tDone!", lambda s: s.has("Done!"))
        keys = b"\t\t\t\r" if all_matches else b"\r"
        ms = measure_key(child, keys, lambda s: s.has("Ln 1, Col 6") and not s.has("Replace:"))
        data = dict(submit_ms=ms, replaced=settle(child), visible=child.screen.has("Done!"))
        # Older builds could leave the new line scrolled off the left.
        if not data["visible"]:
            measure_key(child, b"\x1b[1;5H", lambda s: s.has("Done!"))
        measure_key(child, b"\x1a", lambda s: s.has("Ln 65537, Col 128"))
        measure_key(child, b"\x1b[1;5H", lambda s: s.has("BENCHMARK"))
        close_file(child)
        data["closed"] = settle(child)
    return data


def noisy_picture(folder):
    path = folder / "random.ppm"
    with path.open("wb") as stream:
        stream.write(b"P6\n4096 2560\n255\n")
        rng = random.Random(568701)
        for _ in range(30):
            stream.write(rng.randbytes(1 << 20))
    return path


def write_picture(root):
    with (root / "big.ppm").open("wb") as stream:
        stream.write(b"P6\n4096 2560\n255\n")
        stream.truncate(stream.tell() + 4096 * 2560 * 3)
        stream.write(b"\xff\x80\x20" * (4096 * 16))


def insufficient_memory(work, editor):
    # The RGBA raster alone would fill the whole address space. Refusing
    # this open must leave both the current document and worker usable.
    with session(work, editor, limit=40) as (child, root):
        write_picture(root)
        (root / "small.txt").write_text("A successful second open.\n")
        measure_key(child, b"\x0f\x0cbig.ppm\r", lambda s: s.has("Open failed"))
        measure_key(child, b"\r", lambda s: s.has(MEMO) and not s.has("Open failed"))
        open_file(child, "small.txt", "A successful second open.")
        close_file(child)


def switch_formats(work, editor, log):
    # Small live allocations can pin an otherwise empty heap. RSS alone
    # won't catch this. Verify a fresh 40 MiB raster can still be mapped.
    with session(work, editor, log, graphics=True, limit=64) as (child, root):
        write_picture(root)
        settle(child)
        frames = []
        for _ in range(2):
            open_file(child, log.name, "BENCHMARK")
            close_file(child)
            settle(child)
            frames.append(open_file(child, "big.ppm", None)[1])
            close_file(child)
        if frames[0] != frames[1]:
            raise ValueError("different picture after reopening the log")


def paste(child, body):
    deadline = time.monotonic() + 15
    blocking = os.get_blocking(child.fd)
    os.set_blocking(child.fd, False)
    try:
        for part in (b"\x1b[200~", body, b"\x1b[201~"):
            data = memoryview(part)
            while data:
                if child.reap() or time.monotonic() >= deadline:
                    raise ValueError("editor stopped reading a paste")
                if select.select([], [child.fd], [], .1)[1]:
                    try:
                        data = data[os.write(child.fd, data[:16384]):]
                    except BlockingIOError:
                        continue
    finally:
        os.set_blocking(child.fd, blocking)


def paste_pressure(work, editor):
    with session(work, editor, flags=("--no-journal",), limit=40) as (child, _):
        child.send(b"\x01")
        paste(child, (b"x" * 127 + b"\n") * 98304)
        if not child.wait_screen("Pasted") or not child.screen.has("Ln 98305, Col 1"):
            raise ValueError("large paste missing or incomplete")
        measure_key(child, b"\x1a", lambda s: s.has(MEMO))
        measure_key(child, b"\x19", lambda s: s.has("Ln 98305, Col 1"))
        measure_key(child, b"\x1a", lambda s: s.has(MEMO))
        # Discard the large redo before trying another paste.
        measure_key(child, b"\x01z", lambda s: s.has("Ln 1, Col 2") and not s.has(MEMO))
        measure_key(child, b"\x1a", lambda s: s.has(MEMO))
        settle(child)
        child.send(b"\x01")
        paste(child, b"x" * (32 << 20) + b"\x13\x17\x11")
        if not child.wait_screen("Not enough memory to paste") or not child.screen.has(MEMO):
            raise ValueError("a rejected paste changed the memo or ran a command")
        measure_key(child, b"!", lambda s: s.has("Ln 1, Col 2") and not s.has(MEMO))
        measure_key(child, b"\x1a", lambda s: s.has(MEMO))
        child.send(b"\x0f")
        paste(child, b"x" * (12 << 20))
        if not child.wait_screen("Path too long"):
            raise ValueError("missing warning for a document pasted in the file chooser")
        measure_key(child, b"\x1b", lambda s: s.has(MEMO) and not s.has("Path too long"))


def clipboard_pressure(work, editor):
    # A 16 MiB file fits as editable text. Keeping a second copy on the
    # clipboard at the same time would exceed the process budget.
    source = work / "copy.log"
    source.write_bytes((b"KEEP ME" + b"." * 56 + b"\n") * 262144)
    with session(work, editor, source, flags=("--no-journal",), limit=40) as (child, _):
        measure_key(child, b"\x01\x03", lambda s: s.has("Copied"))
        open_file(child, source.name, "KEEP ME")
        measure_key(child, b"\x01\x18", lambda s: s.has("Not enough memory to cut"))
        measure_key(child, b"\x03", lambda s: s.has("Not enough memory to copy"))
        if not child.screen.has("KEEP ME"):
            raise ValueError("failed Cut removed the selection")
        close_file(child)
        measure_key(child, b"\x1b[1;5F\x16", lambda s: s.has(MEMO + MEMO))
        measure_key(child, b"\x1a", lambda s: s.has(MEMO) and not s.has(MEMO + MEMO))


def recovery_pressure(work, editor):
    # Use a real journal and keep the same disposable home across restarts.
    # Only signal the editor we started in this private PTY.
    with tempfile.TemporaryDirectory(dir=work) as home:
        memo = Path(home) / "memo.txt"
        memo.write_text(MEMO + "\n")
        cache = Path(home) / ".cache/cmedit/journal"
        pty.BINARY = shutil.which("prlimit")
        args = [f"--as={40 << 20}", "--core=0:0", "--", str(editor), memo.name]
        body = (b"RECOVER " + b"x" * 119 + b"\n") * 98304
        child = pty.Session(home, args, cols=120, rows=40)
        try:
            if not child.wait_screen(MEMO):
                raise ValueError("memo missing before journal test")
            child.send(b"\x01")
            paste(child, body)
            if not child.until(lambda: any(cache.glob("*.cmj")), 10) or child.reap():
                raise ValueError("no checkpoint for the large paste")
            os.kill(child.pid, signal.SIGTERM)
            if not child.wait_exit(6) or memo.read_text() != MEMO + "\n":
                raise ValueError("unexpected write to original file")
        finally:
            child.close()
        child = pty.Session(home, args, cols=120, rows=40)
        try:
            if not child.wait_screen("Unsaved Changes Recovered"):
                raise ValueError("missing recovery offer")
            measure_key(child, b"\r\x1b[1;5H", lambda s: s.has("RECOVER"))
            measure_key(child, b"\x13", lambda s: s.has("Saved"))
            child.send(pty.CTRL_Q)
            if not child.wait_exit(6) or child.status or memo.read_bytes() != body + b"\n":
                raise ValueError("recovered file differs")
        finally:
            child.close()
        memo.write_text(MEMO + "\n")
        large = cache / "untitled-7.cmj"
        with large.open("wb") as out:
            out.write(b"cmedit-journal 1\n--\n")
            for _ in range(4):
                out.write(body)
        expected = digest(large)
        child = pty.Session(home, args, cols=120, rows=40)
        try:
            if not child.wait_screen("journal kept for later") or not child.screen.has(MEMO):
                raise ValueError("missing deferred draft notice")
            child.send(pty.CTRL_Q)
            if not child.wait_exit(6) or child.status or expected != digest(large):
                raise ValueError("deferred journal was not preserved")
        finally:
            child.close()


def text_pressure(work, editor):
    # The raw text is larger than the whole process limit. Check both
    # user choices without relying on the exact size of the executable.
    big = work / "long.log"
    with big.open("wb") as stream:
        block = (b"BEGIN   " + b"." * 119 + b"\n") * 2048
        for _ in range(192):
            stream.write(block)
        stream.write(b"FINAL ROW\n")
    with session(work, editor, big, limit=40) as (child, _):
        open_file(child, big.name, "BEGIN")
        if not child.screen.has("read-only paged view"):
            raise ValueError("missing low-memory paging notice")
        measure_key(child, b"\x1b[1;5F", lambda s: s.has("FINAL ROW"))
        measure_key(child, b"x", lambda s: s.has("Paged view is read-only"))
        close_file(child)
    with session(work, editor, big, limit=40, config="paged-view = off\n") as (child, _):
        measure_key(child, b"\x0f\x0clong.log\r", lambda s: s.has("Open failed"))
        if not child.screen.has("Not enough memory to edit"):
            raise ValueError("unexpected open failure with paging disabled")
        measure_key(child, b"\r", lambda s: s.has(MEMO) and not s.has("Open failed"))
    # This one fits as editable text. A nonessential table index does not.
    table = work / "many.csv"
    table.write_bytes(b"1,2\n" * 900000)
    with session(work, editor, table, limit=40, flags=("--no-journal",)) as (child, _):
        open_file(child, table.name, "1,2")
        if not child.screen.has("Not enough memory for the table index"):
            raise ValueError("missing CSV warning")
        measure_key(child, b"x", lambda s: s.has("x1,2"))
        measure_key(child, b"\x1a", lambda s: s.has("1,2") and not s.has("x1,2"))
        close_file(child)


def cancel_loads(work, editor):
    """Optional race check. Wait for real allocations before sending Escape."""
    for cap in (0, 64):
        for name in ("working.csv", "working.gif"):
            with session(work, editor, limit=cap) as (child, root):
                path = root / name
                if path.suffix == ".csv":
                    path.write_bytes(b"Column,North,3,4,5,6,7\n" * 560000)
                else:
                    # Four 1024 x 1024 canvases with 1 x 1 updates. A long
                    # comment keeps the stream open during cancellation.
                    with path.open("wb") as out:
                        out.write(b"GIF89a" + struct.pack("<HHBBB", 1024, 1024, 128, 0, 0))
                        out.write(bytes(3) + b"\xff" * 3)
                        out.write((b"\x21\xf9\x04\x04\x05\0\0\0"
                                   b"\x2c\0\0\0\0\1\0\1\0\0\2\2\x44\1\0") * 4)
                        out.write(b"\x21\xfe")
                        for _ in range(7):
                            out.write(b"\x01x" * 524288)
                        out.write(b"\0;")
                (root / "next.txt").write_text("Ready after cancellation.\n")
                baseline = settle(child)["anon"]
                closed = []
                for _ in range(4):
                    child.send(b"\x0f\x0c" + name.encode() + b"\r")
                    deadline = time.monotonic() + 5
                    while snapshot(child)["anon"] < baseline + 6144:
                        if time.monotonic() > deadline or child.reap():
                            raise ValueError(f"no working set while opening {name}")
                        time.sleep(.002)
                    measure_key(child, b"\x1b[27u", lambda s: s.has("Open cancelled"))
                    open_file(child, "next.txt", "Ready after cancellation.")
                    close_file(child)
                    closed.append(settle(child)["anon"])
                    if not child.screen.has(MEMO) or child.screen.has("[2/2]"):
                        raise ValueError("late result after cancellation")
                if max(closed) - baseline > 4096:
                    raise ValueError(f"large cancelled working set remained for {name}")
                print(f"Cancelled {name}, limit {cap or 'none'}, anonymous KiB after closes {closed}")


def check(work, editor):
    log = work / LOG
    log.write_bytes(dict(workloads())[LOG])
    sample = cycles(work, editor, log, "BENCHMARK", 3)
    steps = actions(work, editor, log)
    baseline = sample["initial"]["anon"]
    closed = [row["closed"]["anon"] for row in sample["rows"]]
    print(f"Anonymous KiB before {baseline}, after log closes {closed}, "
          f"after rejected Find and close {steps['closed']['anon']}, "
          f"after resize {steps['resized']['anon']}")
    # Leave a generous allowance for libraries, stacks and editor caches.
    if max(closed) - baseline > 4096 or steps["closed"]["anon"] - steps["initial"]["anon"] > 4096:
        raise ValueError("retained more than half an 8 MiB log")
    if steps["resized"]["anon"] - steps["small"]["anon"] > 4096:
        raise ValueError("large grids retained in a small terminal")
    if shutil.which("prlimit"):
        for all_matches in (False, True):
            result = replace_selection(work, editor, log, all_matches, limit=40)
            if not result["visible"]:
                raise ValueError("replacement scrolled off screen")
        insufficient_memory(work, editor)
        print("Replace, Replace All, Undo and recovery from an oversized picture passed at 40 MiB")
        switch_formats(work, editor, log)
        print("Reopened a 40 MiB raster after an 8 MiB log twice at 64 MiB")
        text_pressure(work, editor)
        print("Paging, disabled paging, CSV fallback, edit and Undo passed at 40 MiB")
        paste_pressure(work, editor)
        print("12 MiB paste, Undo, Redo, rejected paste and recovery passed at 40 MiB")
        clipboard_pressure(work, editor)
        print("Failed Cut and Copy preserved the selection and clipboard at 40 MiB")
        recovery_pressure(work, editor)
        print("Recovered a 12 MiB paste byte for byte and deferred a 48 MiB journal at 40 MiB")
        picture = noisy_picture(work)
        frames = [cycles(work, editor, picture, None, 1, limit=cap, grid=(224, 74),
                         sixel=True)["rows"][0] for cap in (0, 64)]
        if frames[0]["frame"] != frames[1]["frame"] or frames[1]["wire"] < 8 << 20:
            raise ValueError("missing or different Sixel output")
        print("Large Sixel transfer matched at 64 MiB")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--editor", type=Path, default=ROOT / "cmedit")
    cli.add_argument("--cancel", action="store_true", help="also interrupt in-flight CSV and GIF loads")
    args = cli.parse_args()
    if sys.platform != "linux" or platform.libc_ver()[0] != "glibc":
        print("Skipping the Linux glibc session test")
    else:
        with tempfile.TemporaryDirectory(prefix="session-") as tmp:
            work = Path(tmp)
            env = environment(work)
            os.environ.clear()
            os.environ.update(env)
            check(work, args.editor.resolve())
            if args.cancel:
                if not shutil.which("prlimit"):
                    cli.error("--cancel requires prlimit")
                cancel_loads(work, args.editor.resolve())
