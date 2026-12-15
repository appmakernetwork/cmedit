#!/usr/bin/env python3
"""Exercise the native client in a private X server, optionally through Weston.

No desktop, clipboard, persistent user configuration or shell is inherited.
Requires Xvfb, xdotool and Pillow with XCB. Use --wayland to require Weston.
"""
import argparse
import contextlib
import os
from pathlib import Path
import re
import secrets
import select
import struct
import subprocess as sub
import tempfile
import time
import zipfile

from PIL import Image, ImageGrab, ImageChops

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / 'cmedit-rs'


def until(what, check, timeout=4.0):
    end = time.monotonic() + timeout
    while True:
        result = check()
        if result:
            return result
        if time.monotonic() >= end:
            raise AssertionError('timeout waiting for ' + what)
        time.sleep(0.02)


def stop(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(2)
        except sub.TimeoutExpired:
            p.kill()
            p.wait()


def field(data):
    return struct.pack('>H', len(data)) + data


def isolated(home):
    auth = home / 'authority'
    auth.write_bytes(b'\xff\xff' + field(b'') + field(b'') +
                     field(b'MIT-MAGIC-COOKIE-1') + field(secrets.token_bytes(16)))
    # Only this Python process (Pillow/XCB) and private test clients read it.
    os.environ['XAUTHORITY'] = str(auth)
    return dict(PATH=os.environ['PATH'], HOME=str(home), XAUTHORITY=str(auth),
                XDG_RUNTIME_DIR=str(home), XDG_CONFIG_HOME=str(home / 'config'),
                XDG_CACHE_HOME=str(home / 'cache'), XDG_STATE_HOME=str(home / 'state'),
                XDG_DATA_HOME=str(home / 'data'), SHELL='/bin/sh', LANG='C.UTF-8',
                LD_LIBRARY_PATH=os.environ.get('LD_LIBRARY_PATH', ''))


@contextlib.contextmanager
def display(home, backend):
    env = isolated(home)
    options = ['-extension', 'MIT-SHM'] if backend == 'putimage' else []
    with contextlib.ExitStack() as stack:
        rd, wr = os.pipe()
        try:
            server = sub.Popen(['Xvfb', '-displayfd', str(wr), '-screen', '0', '1440x960x24',
                                '-nolisten', 'tcp', '-noreset', '-auth', env['XAUTHORITY'],
                                *options], env=env, pass_fds=[wr], stdin=sub.DEVNULL)
            stack.callback(stop, server)
            os.close(wr)
            wr = None
            # Xvfb can send the display number and its newline in two
            # writes. Closing the pipe after the first one kills the server.
            deadline = time.monotonic() + 4
            reply = b''
            while b'\n' not in reply and len(reply) < 32:
                remaining = deadline - time.monotonic()
                if remaining <= 0 or not select.select([rd], [], [], remaining)[0]:
                    raise RuntimeError('Xvfb did not start')
                part = os.read(rd, 32 - len(reply))
                if not part:
                    break
                reply += part
            num = reply.removesuffix(b'\n')
            if not reply.endswith(b'\n') or not num.isdigit() or server.poll() is not None:
                raise RuntimeError('Xvfb did not provide a private display')
            env['DISPLAY'] = ':' + num.decode()
        finally:
            os.close(rd)
            if wr is not None:
                os.close(wr)
        client = dict(env)
        if backend == 'wayland':
            sock = 'cmedit-wayland'
            log = home / 'weston.log'
            weston_env = {**env, **{k: v for k, v in os.environ.items() if k.startswith('WESTON_')}}
            weston = sub.Popen(['weston', '--no-config', '--backend=x11', '--shell=kiosk-shell.so',
                                '--renderer=pixman', '--socket=' + sock, '--width=1080',
                                '--height=720', '--idle-time=0', '--log=' + str(log)],
                               cwd=home, env=weston_env, stdin=sub.DEVNULL)
            stack.callback(stop, weston)
            try:
                until('Weston', lambda: weston.poll() is not None or (home / sock).exists())
                assert weston.poll() is None
                client.pop('DISPLAY')  # the test must not fall back to X11
                client['WAYLAND_DISPLAY'] = sock
                yield env, client
            except BaseException:
                if log.exists():
                    print(log.read_text()[-2400:])
                raise
        else:
            yield env, client


class Session:
    def __init__(self, env, home, backend, output):
        self.env = env
        self.home = home
        self.backend = backend
        self.output = output

    def xdo(self, *args, check=True):
        p = sub.run(['xdotool', *map(str, args)], env=self.env,
                    stdout=sub.PIPE, stderr=sub.PIPE, timeout=4)
        if check and p.returncode:
            raise AssertionError(p.stderr.decode())
        return p.stdout.decode('utf8', 'replace').strip()

    def wait_window(self, proc):
        def find():
            if proc.poll() is not None:
                raise AssertionError('window exited early')
            if self.backend == 'wayland':
                ids = self.xdo('search', '--onlyvisible', '--class', 'Weston', check=False)
            else:
                ids = self.xdo('search', '--onlyvisible', '--name', 'CMeDit', check=False)
            return ids.splitlines()[-1] if ids else None
        self.win = until('editor window', find)
        self.xdo('windowfocus', self.win, 'mousemove', '--window', self.win, '200', '75')

    def capture(self, label=None):
        info = self.xdo('getwindowgeometry', '--shell', self.win)
        geom = {k: int(v) for k, v in re.findall(r'(\w+)=(-?\d+)', info)}
        x, y = geom['X'], geom['Y']
        img = ImageGrab.grab(bbox=(x, y, x + geom['WIDTH'], y + geom['HEIGHT']),
                             xdisplay=self.env['DISPLAY']).convert('RGB')
        if label and self.output:
            img.save(self.output / f'{self.backend}-{label}.png')
        return img

    def key(self, *keys):
        self.xdo('key', '--delay', '18', *keys)

    def type(self, text):
        self.xdo('type', '--delay', '7', text)

    def click(self, x, y, button=1):
        self.xdo('mousemove', '--window', self.win, x, y, 'click', button)

    @contextlib.contextmanager
    def launch(self, client, *args):
        p = sub.Popen([str(BIN), '--gui', '--stats-on-exit', *args],
                      stdin=sub.DEVNULL, stdout=sub.PIPE, stderr=sub.PIPE,
                      cwd=self.home, env=client)
        try:
            self.wait_window(p)
            yield p
            self.key('ctrl+q')
            p.wait(timeout=3)
            assert p.returncode == 0, p.returncode
        finally:
            stop(p)
            out, err = p.communicate()
            print(self.backend, err.decode().strip(), flush=True)
            assert not out, 'window sent terminal bytes to stdout'


def page_documents(home):
    pdf = home / "bands.pdf"
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [ 3 0 R 5 0 R ] /Count 2 >>",
    ]
    for color in (b"1 0 0", b"0 0 1"):
        stream = color + b" rg 0 0 400 520 re f"
        objects.append(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 520] "
                       b"/Resources << >> /Contents %d 0 R >>" % (len(objects) + 2))
        objects.append(b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"\nendstream")
    doc = bytearray(b"%PDF-1.4\n")
    positions = []
    for number, obj in enumerate(objects, 1):
        positions.append(len(doc))
        doc += b"%d 0 obj\n" % number + obj + b"\nendobj\n"
    at = len(doc)
    doc += b"xref\n0 7\n0000000000 65535 f \n"
    for pos in positions:
        doc += b"%010d 00000 n \n" % pos
    doc += b"trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % at
    pdf.write_bytes(doc)

    word = home / "paper.docx"
    with zipfile.ZipFile(word, 'w', zipfile.ZIP_DEFLATED) as z:
        z.writestr('[Content_Types].xml',
                   '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
                   '<Default Extension="xml" ContentType="application/xml"/></Types>')
        z.writestr('_rels/.rels',
                   '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
                   '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/'
                   'relationships/officeDocument" Target="word/document.xml"/></Relationships>')
        z.writestr('word/document.xml',
                   '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                   '<w:body><w:p><w:r><w:rPr><w:b/><w:sz w:val="52"/><w:color w:val="CC3322"/></w:rPr>'
                   '<w:t>CMeDit window test</w:t></w:r></w:p><w:p><w:r><w:t>Visible text on a page.'
                   '</w:t></w:r></w:p></w:body></w:document>')
    return pdf, word


def document_checks(s, client, home):
    pdf, word = page_documents(home)
    def count(rgb):
        image = s.capture()
        return next((n for n, color in image.getcolors(65536) or [] if color == rgb), 0)

    # A GIF can repaint the same rectangle without touching any cells.
    # Sample actual window pixels so a stale native-surface cache fails.
    gif = home / "loop.gif"
    colours = [(249, 21, 85), (12, 160, 218)]
    first, second = [Image.new("RGB", (224, 144), c) for c in colours]
    first.save(gif, save_all=True, append_images=[second], loop=0, duration=180)
    with s.launch(client, gif):
        for colour in colours + colours[:1]:
            until("animation frame", lambda: count(colour) > 18000)
        s.capture("gif")
        s.key("e")
        time.sleep(0.2)
        pinned = max(colours, key=count)
        for _ in range(6):
            assert count(pinned) > 12000, "GIF changed during an edit"
            time.sleep(0.075)
        s.key("Escape")
        until("resumed animation", lambda: count(colours[1-colours.index(pinned)]) > 18000)
    webp = home / "sample.webp"
    first.save(webp, "WEBP", lossless=True)
    with s.launch(client, webp):
        until("WebP pixels", lambda: count(colours[0]) > 18000)
        s.capture("webp")
    print(s.backend, "GIF looping, editing pause, resume and WebP passed", flush=True)

    with s.launch(client, pdf):
        until("red first page", lambda: count((255, 0, 0)) > 100000)
        s.key("Next")
        until("blue second page", lambda: count((0, 0, 255)) > 100000)
        s.capture("page")
        s.key("w")
        until("fit width", lambda: count((0, 0, 255)) > 350000)
        s.capture("page-width")
        s.key("alt+t")
        until("leave page view", lambda: count((0, 0, 255)) < 1000)
    with s.launch(client, word):
        until("Word page", lambda: count((255, 255, 255)) > 100000)
        s.capture("docx")
        s.key("alt+t")
        until("reflow", lambda: count((255, 255, 255)) < 50000)
        s.key("alt+t")
        until("back to Word page", lambda: count((255, 255, 255)) > 100000)

    folder = home / "grid"
    folder.mkdir()
    picture = folder / "photo.png"
    color = (208, 84, 40)
    Image.new("RGB", (350, 220), color).save(picture)
    (folder / "text.txt").write_text("Document thumbnail\n\nHello!\n")
    with s.launch(client, folder):
        until("thumbnail", lambda: count(color) > 500)
        s.capture("grid")
        s.key("Home", "Right", "space")
        until("Quick Look", lambda: count(color) > 100000)
        s.capture("quick-look")
        s.key("Escape")
        until("grid restored", lambda: 500 < count(color) < 30000)
        s.key("ctrl+2", "F2")
        s.type("renamed")
        s.capture("details")
        s.key("Return")
        until("rename on disk", lambda: (folder / "renamed.png").exists())
        assert not picture.exists()
    print(s.backend, "PDF paging, Word reflow, Quick Look and inline rename passed", flush=True)


def run(backend, output):
    with tempfile.TemporaryDirectory(prefix='cm-gui-') as tmp:
        home = Path(tmp)
        with display(home, backend) as (env, client):
            s = Session(env, home, backend, output)
            path = home / 'native.txt'
            path.write_text('one two three\nnext\n')
            with s.launch(client, '--no-line-numbers', path) as proc:
                until('painted text', lambda: len(s.capture().getcolors(65536) or []) > 20)
                first = s.capture('initial')
                assert first.width >= 900 and first.height >= 600, first.size
                s.key('End')
                s.type(' Rust')
                s.key('ctrl+s')
                until('file save', lambda: path.read_text() == 'one two three Rust\nnext\n')
                second = s.capture('edited')
                assert ImageChops.difference(first, second).getbbox()
                if backend != 'wayland':
                    until('title change', lambda: 'native.txt' in s.xdo('getwindowname', s.win))
                    s.xdo('windowsize', s.win, 877, 529)
                    until('resize', lambda: s.capture().size == (877, 529))
                s.key('ctrl+o')
                time.sleep(0.13)
                dialog = s.capture('dialog')
                s.key('Escape')
                time.sleep(0.12)
                assert ImageChops.difference(dialog, s.capture()).getbbox(), 'no dialog'
                s.click(5, 50)
                s.type('OK')
                s.key('ctrl+s')
                until('click to edit', lambda: path.read_text() == 'one two three Rust\nOKnext\n')
                # A burst can outrun the second Wayland buffer. Once the
                # display releases it, the final frame must catch up.
                s.key('ctrl+End')
                s.xdo('type', '--delay', '0', 'rapidinput' * 7)
                s.key('ctrl+s')
                until('batch save', lambda: 'rapidinput' * 7 in path.read_text())
                s.key('ctrl+a', 'ctrl+c', 'Right')
                s.key('X', 'ctrl+q')
                time.sleep(0.12)
                assert proc.poll() is None, 'lost unsaved change on quit'
                s.capture('dirty-quit')
                s.key('Escape', 'ctrl+z')
                s.key('ctrl+s')
                until('undo', lambda: path.read_text().rstrip().endswith('rapidinput' * 7))
                print(backend, 'edit, save, dialog, mouse, burst, clipboard, dirty quit and redraw passed', flush=True)
            doc = home / 'notes.md'
            original = '# Big heading\n## Small heading\nNormal **bold** and *italic* and `code`.\n> A quoted sentence\n\n- [Example](https://example.org)\n'
            doc.write_text(original)
            with s.launch(client, '--prose', '--line-numbers', doc):
                def prose():
                    img = s.capture()
                    return len(img.crop((40, 22, 320, 55)).getcolors(4096) or []) > 20
                until('proportional heading', prose)
                s.capture('prose')
                s.click(92, 105)
                s.type('Z')
                s.key('ctrl+s')
                until('prose click', lambda: 'Z' in doc.read_text().splitlines()[2])
                s.key('ctrl+z', 'ctrl+s')
                until('prose undo', lambda: doc.read_text() == original)
                print(backend, 'proportional editing and lossless undo passed', flush=True)
            red = (219, 40, 11)
            svg = home / 'sample.svg'
            svg.write_text('<svg xmlns="http://www.w3.org/2000/svg" width="380" height="200">'
                           '<rect width="380" height="200" fill="#db280b"/></svg>')
            png = home / 'sample.png'
            Image.new('RGB', (128, 96), red).save(png)
            for doc in [svg, png]:
                with s.launch(client, doc):
                    def center():
                        shot = s.capture()
                        return shot.getpixel((shot.width // 2, shot.height // 2))
                    until('pixel view ' + doc.suffix, lambda: center() == red)
                    if doc == svg:
                        s.key('alt+t')
                        until('editable source', lambda: center() != red)
                        s.key('alt+t')
                        until('SVG preview', lambda: center() == red)
                    s.key('alt+f')
                    time.sleep(0.09)
                    s.capture(doc.suffix[1:] + '-menu')
                    s.key('Escape')
                    until('menu removed', lambda: center() == red)
            print(backend, 'SVG source toggling and image previews passed', flush=True)
            document_checks(s, client, home)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--wayland', action='store_true')
    parser.add_argument('--only', choices=['x11', 'putimage', 'wayland'])
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    if args.output:
        args.output.mkdir(exist_ok=True, parents=True)
    for mode in ([args.only] if args.only else ['x11', 'putimage'] + ['wayland'] * args.wayland):
        run(mode, args.output)
