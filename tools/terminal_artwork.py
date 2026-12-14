#!/usr/bin/env python3
"""Exercise real Kitty graphics in Kitty and Ghostty on a private X server.

Only synthetic files, keystrokes and mouse events are used. The input log
belongs to the disposable child PTY, never the invoking shell or desktop.
Requires Xvfb, xdotool, script (util-linux), Pillow and the selected terminals.
"""
import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import subprocess
import tempfile
import time

from PIL import Image
from gui_test import BIN, Session, display, page_documents, stop, until


def command(name):
    exe = shutil.which(os.getenv(name.upper(), name))
    if not exe:
        raise RuntimeError('missing ' + name + ' (set ' + name.upper() + ' to its path)')
    if name == 'kitty':
        return [exe, '--config', 'NONE', '-o', 'linux_display_server=x11',
                '-o', 'initial_window_width=106c', '-o', 'initial_window_height=39c',
                '-o', 'font_size=11', '-o', 'remember_window_size=no',
                '-o', 'confirm_os_window_close=0', '--']
    return [exe, '--config-default-files=false', '--gtk-single-instance=false',
            '--window-decoration=false', '--window-width=106', '--window-height=39',
            '--font-size=11', '--confirm-close-surface=false', '-e']


@contextmanager
def terminal(name, output, root, graphics=False):
    with tempfile.TemporaryDirectory(prefix='cm-graphics-') as tmp:
        home = Path(tmp)
        with display(home, 'x11') as (env, client):
            client.update(LIBGL_ALWAYS_SOFTWARE='1', GDK_BACKEND='x11', GTK_A11Y='none',
                          GIO_USE_VFS='local', GTK_USE_PORTAL='0', NO_AT_BRIDGE='1',
                          DBUS_SESSION_BUS_ADDRESS='unix:path=' + tmp + '/no-bus')
            session = Session(env, home, name, output)
            args = [str(BIN), *(['--text-render=kitty'] if graphics else []), str(root)]
            data, wire = home / 'in.raw', home / 'out.raw'
            log = home / 'terminal.log'
            cmd = command(name) + ['script', '-qefc', shlex.join(args),
                                   '--log-in', str(data), '--log-out', str(wire)]
            with log.open('wb') as err:
                proc = subprocess.Popen(cmd, env=client, cwd=home, start_new_session=True,
                                        stdin=subprocess.DEVNULL, stdout=err, stderr=err)
            try:
                def find():
                    assert proc.poll() is None, 'terminal exited before opening the editor'
                    ids = session.xdo('search', '--onlyvisible', '--name', '.*', check=False)
                    for win in ids.splitlines()[::-1]:
                        info = session.xdo('getwindowgeometry', '--shell', win, check=False)
                        match = re.search(r'WIDTH=(\d+)', info)
                        if match and 420 < int(match[1]) < 1440:
                            return win
                session.win = until(name + ' window', find, 8)
                session.xdo('windowfocus', session.win, 'mousemove', 1390, 900)
                until('terminal probe', lambda: wire.exists() and b'i=31' in wire.read_bytes())
                yield session, data, wire
                session.key('ctrl+q')
                assert proc.wait(6) == 0
                assert 'ENOENT: image not found' not in log.read_text(errors='replace')
            except BaseException:
                if data.exists():
                    print('synthetic input', repr(data.read_bytes()[-360:]))
                    session.capture("failure")
                print(log.read_text(errors='replace')[-1400:])
                raise
            finally:
                if proc.poll() is None:
                    try:
                        os.killpg(proc.pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                    stop(proc)


def count(s, color):
    return next((n for n, c in s.capture().getcolors(65536) or [] if c == color), 0)


def grid(name, output, folder):
    # Sample the designed brown folder outline. A single surviving placement
    # or just the mini icons in the explorer cannot satisfy this threshold.
    outline = (145, 106, 31)
    with terminal(name, output, folder, graphics=True) as (s, data, wire):
        def restored(label):
            until(label, lambda: count(s, outline) > 2400, 8)
            time.sleep(.25)  # let late colour replies and redraws settle
            assert count(s, outline) > 2400, label
            s.capture(label)
        restored('grid')
        assert count(s, (208, 59, 122)) > 400, 'IMG tile missing'
        s.key('Right', 'Right', 'Down', 'Up')
        restored('selection')
        s.key('ctrl+2')
        until('details', lambda: b',c=2,r=1\x1b\\' in wire.read_bytes()
              and count(s, outline) < 1000)
        s.capture('details')
        s.key('ctrl+1')
        restored('restored')
        for width, height in [(800, 520), (1080, 740)]:
            mark = wire.stat().st_size
            s.xdo('windowsize', s.win, width, height)
            until('resize erase', lambda: b'\x1b[2J' in wire.read_bytes()[mark:])
            restored('resize-' + str(width))
        s.key('alt+v')
        until('View dropdown', lambda: b',z=2\x1b\\' in wire.read_bytes()[mark:])
        s.capture('menu')
        s.key('Escape')
        restored('dismissed')
        print(name, 'shared icons, selection, details, resize and menu passed', flush=True)
        document(name, s, data, wire)


def document(name, s, data, wire):
    measure = re.compile(rb'\x1b\[6;(\d+);(\d+)t')
    height, width = map(int, measure.findall(data.read_bytes())[-1])
    mark = wire.stat().st_size
    s.type('notes')
    s.key('Return')
    until('open text with sidebar', lambda: b'i=210' in wire.read_bytes()[mark:])
    s.key('alt+w')
    until('graphical Window menu', lambda: b'i=239' in wire.read_bytes()[mark:])
    time.sleep(.2)
    s.capture('window')
    s.key('Escape')
    mark = wire.stat().st_size
    if name == 'kitty':
        # This goes to the editor in Kitty. A 200% text zoom should leave
        # the explorer divider visible all the way down the window.
        s.key(*['ctrl+equal'] * 7)
        full = rb'i=210\d+,s=\d+,v=%d,' % (2 * height)
        until('200% editor zoom', lambda: re.search(full, wire.read_bytes()[mark:]))
        time.sleep(.25)
        img = s.capture('zoom')
        y0, y1 = 3 * height, img.height - 5 * height
        assert any(all(img.getpixel((x, y)) == (108, 118, 164) for y in range(y0, y1))
                   for x in range(29 * width, 30 * width)), 'truncated explorer on zoom'
    else:
        # Ghostty itself consumes Ctrl+= and changes the terminal cell.
        before = data.stat().st_size
        s.key('ctrl+equal')
        until('font size recheck', lambda: measure.search(data.read_bytes()[before:]))
        height, width = map(int, measure.findall(data.read_bytes())[-1])
        fresh = rb'i=210\d+,s=\d+,v=%d,' % height
        until('recomputed text size', lambda: re.search(fresh, wire.read_bytes()[mark:]))
        mark = wire.stat().st_size
        s.key('alt+f')
        menu = rb'i=239\d+,s=\d+,v=%d,' % height
        until('recomputed dropdown size', lambda: re.search(menu, wire.read_bytes()[mark:]))
        time.sleep(.2)
        s.capture('zoom')
        s.key('Escape')
    print(name, 'graphical text, Window menu and zoom passed', flush=True)


def pages(name, output, documents):
    # Seeing page commands on the wire is insufficient. A later row of
    # empty cells can still cover the rendered page on the real display.
    for path, color in zip(documents, ((255, 0, 0), (255, 255, 255))):
        kind = path.suffix[1:]
        with terminal(name, output, path, graphics=True) as (s, _, wire):
            until(kind + ' first page', lambda: count(s, color) > 100000, 10)
            s.key('w')
            until(kind + ' fit width', lambda: count(s, color) > 350000, 10)
            mark = wire.stat().st_size
            s.key('alt+v')
            until('menu above page', lambda: b',z=11\x1b\\' in wire.read_bytes()[mark:])
            time.sleep(.2)
            assert count(s, color) > 150000, 'page hidden under menu'
            s.capture(kind + '-menu')
            s.key('Escape', 'alt+t')
            until('text reflow', lambda: count(s, color) < 50000)
            s.key('alt+t')
            until('return from reflow', lambda: count(s, color) > 100000)
            s.capture(kind + '-page')
        print(name, kind, 'page, width, menu and reflow passed', flush=True)


def repeat_mouse_modes(s, data, wire, graphics, cycles):
    """Mix real motion with rapid changes of coordinate reporting."""
    start = data.stat().st_size
    sent = wire.stat().st_size
    pixel = b'\x1b[?1016;1$y'
    cell = b'\x1b[?1016;2$y'
    for i in range(cycles):
        for step, (key, reply) in enumerate((
            ('e', pixel), ('alt+f', cell), ('Escape', pixel), ('e', cell),
            ('ctrl+n', pixel if graphics else None),
            ('ctrl+f', cell if graphics else None),
            ('Escape', pixel if graphics else None),
            ('ctrl+w', cell if graphics else None),
        )):
            mark = data.stat().st_size
            s.key(key)
            if reply:
                until(key + ' mouse mode', lambda: reply in data.read_bytes()[mark:], 6)
            if step == 0 and i % 5 == 0:
                s.key('Tab', 'Tab')
            move = []
            for j in range(4):
                move += ['mousemove', '--window', s.win,
                         105 + (11 * i + step) % 125 + 30 * j, 244 + (i + step) % 75 + 25 * j]
            s.xdo(*move)
    until('picture after switching', lambda: count(s, (106, 136, 128)) > 50000)
    reports = data.read_bytes()[start:]
    restores = wire.read_bytes()[sent:].count(b'\x1b[?1016l\x1b[?1006h\x1b[?1016$p')
    assert restores >= cycles * (4 if graphics else 2)
    assert b'\x1b[M' not in reports and reports.count(b'\x1b[<') >= cycles
    print(s.backend, 'graphics' if graphics else 'cells', cycles, 'cycles,',
          reports.count(b'\x1b[<'), 'SGR mouse events,', restores, 'restores', flush=True)


def picture(name, output, path, graphics, cycles):
    with terminal(name, output, path, graphics) as (s, data, wire):
        until('test picture', lambda: count(s, (106, 136, 128)) > 50000, 8)
        s.key('e')
        accent = (98, 197, 255)
        until('selected tool', lambda: count(s, accent) > 70)
        s.capture('palette' if graphics else 'cell-palette')
        if graphics:
            s.key('alt+f')
            until('File menu covers selected tool', lambda: count(s, accent) == 0)
            assert b',z=11\x1b\\' in wire.read_bytes()
            s.capture('palette-menu')
            s.key('Escape')
            until('tools restored', lambda: count(s, accent) > 70)
        s.key('e')
        until('viewing', lambda: count(s, accent) == 0)
        s.key('ctrl+n')
        until('new document', lambda: count(s, (106, 136, 128)) == 0)
        until('cell reports', lambda: b'\x1b[?1016l\x1b[?1006h\x1b[?1016$p' in wire.read_bytes())
        s.xdo('windowfocus', s.win)
        # Wait for startup animations and GTK window focus to settle.
        time.sleep(.6)
        mark = data.stat().st_size
        for i in range(12):
            s.xdo('mousemove', '--window', s.win, 130 + 17 * i, 220 + 4 * i)
            time.sleep(.02)
        s.click(32, 10)
        until('button release', lambda: re.search(rb'\x1b\[<0;\d+;\d+m', data.read_bytes()[mark:]))
        packets = data.read_bytes()[mark:]
        assert b'\x1b[M' not in packets, 'X10 bytes reached the document'
        assert b'\x1b[<35;' in packets, 'missing motion reports'
        assert b'\x1b[?1016l\x1b[?1006h\x1b[?1016$p' in wire.read_bytes()
        s.key('Escape')
        if cycles:
            s.key('ctrl+w')
            until('return to picture', lambda: count(s, (106, 136, 128)) > 50000)
            repeat_mouse_modes(s, data, wire, graphics, cycles)
        print(name, 'graphics' if graphics else 'cells', 'palette and mouse transitions passed', flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--only', choices=('kitty', 'ghostty'))
    ap.add_argument('--output', type=Path)
    ap.add_argument('--mouse-cycles', type=int, default=0,
                    help='additional picture/menu/document/Find loops per display mode')
    args = ap.parse_args()
    if not 0 <= args.mouse_cycles <= 100:
        ap.error('--mouse-cycles must be between 0 and 100')
    if args.output:
        args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='cm-art-') as tmp:
        folder = Path(tmp) / 'Files'
        folder.mkdir()
        for directory in ('Archives', 'Books', 'Documents', 'Music', 'Pictures', 'Videos', 'Work'):
            (folder / directory).mkdir()
        for file in ('apple.jpg', 'blue.svg', 'cat.gif', 'design.pdf', 'docs.docx',
                     'editor.rs', 'font.ttf', 'icon.png', 'LICENSE', 'list.csv', 'main.go',
                     'Main.hs', 'Makefile', 'map.js', 'module.ts', 'notes.md', 'options.json'):
            (folder / file).touch()
        (folder / 'notes.md').write_text(
            '# Notes and tasks\n\n[Guide](docs/guide.md)\n\n'
            'Wide letters in Window and Work\n\n## Installation\n\n'
            '```bash\n./install.sh\n```\n\n' * 5)
        source = Path(tmp) / 'test.png'
        Image.new('RGB', (384, 384), '#6a8880').save(source)
        documents = page_documents(Path(tmp))
        for name in ([args.only] if args.only else ['kitty', 'ghostty']):
            grid(name, args.output, folder)
            for graphics in (False, True):
                picture(name, args.output, source, graphics, args.mouse_cycles)
            pages(name, args.output, documents)


if __name__ == '__main__':
    main()
