"""Run CMeDit's DOCX terminal tests against the release binary.
The GHC collection-log test uses RSS after repeated open/close cycles on Rust.
"""
import os
from pathlib import Path
import subprocess
import shutil
import sys
import tempfile

sys.dont_write_bytecode = True
bench = Path(os.environ.get("REFERENCE", "../cmedit")).resolve() / "docs/plans/bench"
sys.path.insert(0, str(bench))
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"):
    os.environ.pop(key, None)
import pty_docx as suite

suite.pj.BINARY = str(Path("cmedit-rs").resolve())
original = suite.setup
os.environ["TMPDIR"] = tempfile.gettempdir()
fixtures = Path("target/docx/fixtures").resolve()
os.environ.setdefault("DOCX_FIXTURES", str(fixtures))
if not (Path(os.environ["DOCX_FIXTURES"]) / "prose_05p_serif.docx").exists():
    subprocess.run([sys.executable, bench / "docx/gen_docx.py", fixtures], stdout=subprocess.DEVNULL, check=True)


def setup(*args, **kwargs):
    home, path = original(*args, **kwargs)
    (Path(home) / ".config/cmedit-rs").symlink_to("cmedit", target_is_directory=True)
    return home, path


def idle_close():
    home, path = setup("docx-view = page\n", "prose_12p_sans.docx")
    other = Path(home) / "notes.txt"
    other.write_text("ordinary text\n")
    paths = []
    for i in range(5):
        copy = Path(home) / f"copy-{i}.docx"
        shutil.copyfile(path, copy)
        paths.append(str(copy))
    try:
        s = suite.RawSession(home, [*paths, str(other)], rows=suite.ROWS, cols=suite.COLS)
        try:
            suite.kitty_replies(s)
            suite.check(s.until(lambda: bool(suite.placements(s)), 12), "missing first page")
            suite.settled(s)
            s.pump(1.5)
            start = suite.proc_stat(s.pid)
            s.pump(2.0)
            fraction = (suite.proc_stat(s.pid) - start) / os.sysconf("SC_CLK_TCK") / 2
            suite.check(fraction < 0.05, "idle worker remained busy")
            samples = [suite.rss_kb(s.pid)]
            for i in range(len(paths)):
                mark = len(s.raw)
                s.send(suite.CTRL_W)
                if i + 1 < len(paths):
                    suite.check(s.until(lambda: bool(suite.placements(s, mark)), 10), "next copy not shown")
                    s.pump(0.6)
                else:
                    suite.check(s.wait_screen("ordinary text", 5), "did not return to text")
                    s.pump(0.3)
                samples.append(suite.rss_kb(s.pid))
            print("  idle CPU %.1f%%, RSS (KiB) through close cycles %s" % (100*fraction, samples))
            suite.check(samples[-1] <= max(samples[:2])+8192, "closing kept the document surfaces")
            s.send(suite.CTRL_Q)
            suite.check(s.wait_exit(5), "did not exit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def go_to():
    home, path = setup("docx-view = page\n", "prose_25p_mixed.docx")
    try:
        s = suite.RawSession(home, [path], rows=suite.ROWS, cols=suite.COLS)
        try:
            suite.check(s.wait_screen("Page 1/", 12), "no first page")
            s.send(b"\x07")
            suite.check(s.wait_screen("Go to Page", 5), "no page dialog")
            s.send(b"12\r")
            suite.check(s.wait_screen("Page 12/", 10), "page jump did not resolve")
            s.send(suite.ALT_T)
            suite.check(s.until(lambda: suite.status(s) is None, 5), "did not open reflow")
            s.send(suite.ALT_T)
            suite.check(s.wait_screen("Page 12/", 10), "lost place")
            s.send(suite.CTRL_Q)
            suite.check(s.wait_exit(5), "did not exit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


if __name__ == "__main__":
    suite.setup = setup
    suite.SCENARIOS[3] = ("d. idle CPU and RSS through five closes (Rust)", idle_close)
    suite.SCENARIOS.append(("g. Go to Page and return from reflow", go_to))
    if sys.argv[1:]:
        suite.SCENARIOS = [(k, f) for k, f in suite.SCENARIOS if k[0] in sys.argv[1:]]
    suite.main()
