"""Window title, background notifications, host splits and Yarn PnP linting."""
import os
import re
import stat
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
import pty_session as pty

ROOT = Path(__file__).resolve().parents[1]
pty.BINARY = str(ROOT / "cmedit")
OUT, IN = b"\x1b[O", b"\x1b[I"


def script(path, body):
    path.write_text(body)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


def titles(s):
    return [m.decode() for m in re.findall(rb"\x1b\]0;([^\x07\x1b]*)\x07", s.received)]


def notes(s):
    return [m.decode() for m in re.findall(rb"\x1b\]9;([^\x07\x1b]*)\x07", s.received)]


def run(name, test, args=(), config="", files=None, env=None):
    with tempfile.TemporaryDirectory(prefix="cmedit-desktop-") as home:
        base = Path(home)
        (base / ".config/cmedit").mkdir(parents=True)
        (base / ".config/cmedit/config").write_text(config)
        for file, text in (files or {}).items():
            (base / file).parent.mkdir(parents=True, exist_ok=True)
            (base / file).write_text(text)
        extra = env(base) if env else {}
        s = pty.Session(home, args, rows=30, cols=100, extra_env={"SHELL": "/bin/bash", **extra})
        try:
            test(s, base)
        except AssertionError:
            print(s.screen.text(), notes(s), titles(s)[-3:], sep="\n")
            raise
        finally:
            s.close()
    print(name, "ok", flush=True)


def title(s, base):
    assert s.until(lambda: titles(s)[-1:] == ["one.txt — CMeDit"], 5)
    push, first = s.received.index(b"\x1b[22;0t"), s.received.index(b"\x1b]0;")
    assert push < first
    s.type("x")
    assert s.until(lambda: titles(s)[-1] == "● one.txt — CMeDit", 3)
    s.send(b"\x1a")
    assert s.until(lambda: titles(s)[-1] == "one.txt — CMeDit", 3)
    # An unchanged title is not repeated with every frame.
    assert len(titles(s)) == 3
    s.send(b"\x11")
    assert s.wait_exit(5)
    assert s.received.rstrip().endswith(b"\x1b[23;0t")


def hostile_title(s, base):
    # An escape in a file name must not reach the terminal.
    assert s.until(lambda: titles(s), 5)
    assert titles(s)[-1] == "a]0;evil.txt — CMeDit", titles(s)


def search(s, term):
    s.send(b"\x1b[102;6u")  # Ctrl+Shift+F
    assert s.wait_screen("Search", 3)
    s.type(term)
    s.send(b"\r")


def search_notes(s, base):
    assert s.wait_screen("one.txt", 5)
    search(s, "needle")
    assert s.wait_screen("2 results", 5) or s.screen.has("2 match")
    s.pump(0.3)
    assert notes(s) == [], "focused windows stay quiet"
    s.send(b"\x1b")
    s.pump(0.2)
    search(s, "hay")
    s.send(OUT)
    # Whatever finished before focus was lost stays silent, so ask again.
    s.type("s")
    s.send(b"\r")
    assert s.until(lambda: "Search finished: 1 match" in notes(s), 5)


def panel(s):
    s.send(b"\x1b[96;5u")
    s.pump(1.2)


def command_notes(s, base):
    panel(s)
    s.type("sleep 1.3; true\r")
    s.pump(2.2)
    assert notes(s) == [], "the panel is in view"
    s.type("sleep 1.3; false\r")
    s.pump(0.2)
    s.send(OUT)
    assert s.until(lambda: len(notes(s)) == 1, 6)
    assert "sleep 1.3; false" in notes(s)[0], notes(s)
    s.send(IN)
    s.pump(0.2)
    s.type("sleep 0.4; printf '\\033]9;from the child\\007'\r")
    s.pump(0.1)
    s.send(OUT)
    assert s.until(lambda: "from the child" in notes(s), 4)


def loading(s, base):
    s.send(OUT)
    assert s.until(lambda: "Finished loading big.txt" in notes(s), 10)


def scrollback(s, base):
    panel(s)
    s.type("for i in $(seq 1 90); do echo row-$i; done\r")
    assert s.wait_screen("row-90", 4)
    s.send(b"\x1b[96;5u")  # back to the document, then the palette
    s.send(b"\x1b[112;6u")
    s.pump(0.3)
    s.type("scrollback as")
    assert s.wait_screen("Open Scrollback as Document", 3)
    s.send(b"\r")
    assert s.wait_screen("Terminal 1 scrollback", 3)
    s.send(b"\x06")
    s.pump(0.3)
    s.type("row-2 ")
    s.send(b"\x1b")
    s.send(b"\x1b[1;5H")
    s.pump(0.3)
    assert s.screen.has("row-2\n") or s.screen.has("row-2 "), "early rows are kept"


def two_pages():
    objects = ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>"]
    for n in (5, 6):
        objects.append("<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Contents "
                       f"{n} 0 R/Resources<</Font<</F 7 0 R>>>>>>")
    for word in ("first", "second"):
        body = f"BT /F 20 Tf 20 200 Td ({word} page) Tj ET"
        objects.append(f"<</Length {len(body)}>>stream\n{body}\nendstream")
    objects.append("<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>")
    out = "%PDF-1.4\n"
    for i, body in enumerate(objects, 1):
        out += f"{i} 0 obj\n{body}\nendobj\n"
    return out + "trailer<</Root 1 0 R>>\n"


def pages(s, base):
    assert s.wait_screen("Page 1 of 2", 5)
    s.send(b"n")
    assert s.wait_screen("Page 2 of 2", 3)
    s.send(b"p")
    assert s.wait_screen("Page 1 of 2", 3)


def fake_tmux(base):
    (base / "bin").mkdir()
    script(base / "bin/tmux", '#!/bin/sh\nfor a; do echo "$a" >> "$HOME/tmux.log"; done\n')
    return {"TMUX": "/x,1,0", "PATH": f"{base}/bin:{os.environ['PATH']}"}


def split(s, base):
    assert s.wait_screen("Quit", 5)
    s.send(b"\x1bf")
    assert s.wait_screen("Open Terminal Here (Host Split)", 3)
    s.send(b"\x1b")
    s.pump(0.2)
    s.send(b"\x1b[112;6u")
    s.pump(0.3)
    s.type("host split")
    s.pump(0.3)
    s.send(b"\r")
    assert s.wait_screen("Opened a tmux pane", 5)
    want = ["split-window", "-v", "-c", str(base.resolve())]
    assert (base / "tmux.log").read_text().split("\n")[:-1] == want


def no_host(s, base):
    assert s.wait_screen("Quit", 5)
    s.send(b"\x1bf")
    s.pump(0.3)
    assert not s.screen.has("Host Split")


PNP = """
const path=require('path');
module.exports={setup(){require('fs').writeFileSync(path.join(__dirname,'ran'),'')},
resolveRequest(name){if(!name.startsWith('eslint/'))throw Error('no');
return path.join(__dirname,'zip',name)}};
// ["eslint", ["stylelint"
"""
ESLINT = """
let s='';process.stdin.on('data',d=>s+=d).on('end',()=>{
console.log('/a.js\\n  1:1  error  zipped '+s.trim()+' '+process.argv[2]+'  no-undef\\n')});
"""
FILES = {
    ".pnp.cjs": PNP,
    "a.js": "foo\n",
    "zip/eslint/package.json": '{"bin":{"eslint":"./bin.js"}}',
    "zip/eslint/bin.js": ESLINT,
}


def pnp(s, base):
    assert s.wait_screen("zipped foo --format", 8)


def pnp_off(s, base):
    assert s.wait_screen("foo", 5)
    s.pump(2.0)
    assert not (base / "ran").exists(), "workspace code needs lint-local"


def main():
    run("title", title, ["one.txt"], files={"one.txt": "hello\n"})
    evil = "a\x1b]0;evil\x07.txt"
    run("hostile title", hostile_title, [evil], files={evil: "hello\n"})
    run("search", search_notes, ["."], files={"one.txt": "needle\nneedle\nhays\n"})
    run("commands", command_notes, config="terminal-notify-after = 1\n")
    run("loading", loading, ["big.txt"], files={"big.txt": "some line of text\n" * 2_500_000})
    run("scrollback", scrollback)
    run("pages", pages, ["two.pdf"], files={"two.pdf": two_pages()})
    run("split", split, env=fake_tmux)
    run("no host", no_host)
    run("yarn", pnp, ["a.js"], "lint-local = on\n", FILES)
    run("yarn off", pnp_off, ["a.js"], "", FILES)
    print("Desktop tests passed")


if __name__ == "__main__":
    main()
