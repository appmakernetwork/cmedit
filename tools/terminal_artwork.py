#!/usr/bin/env python3
"""Exercise Kitty graphics in Kitty and Ghostty, or Sixel in XTerm, on private X.

Only synthetic files, keystrokes and mouse events are used. The input log
belongs to the disposable child PTY, never the invoking shell or desktop.
Requires Git, Xvfb, xdotool, script (util-linux), Pillow and the selected terminals.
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


def command(name, points=11):
    exe = shutil.which(os.getenv(name.upper(), name))
    if not exe:
        raise RuntimeError('missing ' + name + ' (set ' + name.upper() + ' to its path)')
    if name == 'xterm':
        return [exe, '-ti', 'vt340', '-xrm', '*allowWindowOps: true',
                '-xrm', '*numColorRegisters: 256', '-xrm', '*sixelScrolling: true',
                '-xrm', '*metaSendsEscape: true', '-xrm', '*altSendsEscape: true',
                '-xrm', '*modifyOtherKeys: 2', '-xrm', '*eightBitInput: false',
                '-geometry', '106x39', '-fa', 'DejaVu Sans Mono', '-fs', str(points),
                '-bg', '#171827', '-fg', '#c7c7d3', '-e']
    if name == 'kitty':
        return [exe, '--config', 'NONE', '-o', 'linux_display_server=x11',
                '-o', 'initial_window_width=106c', '-o', 'initial_window_height=39c',
                '-o', f'font_size={points}', '-o', 'remember_window_size=no',
                '-o', 'confirm_os_window_close=0', '--']
    return [exe, '--config-default-files=false', '--gtk-single-instance=false',
            '--window-decoration=false', '--window-width=106', '--window-height=39',
            f'--font-size={points}', '--confirm-close-surface=false', '-e']


@contextmanager
def terminal(name, output, root, graphics=False, points=11):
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
            cmd = command(name, points) + ['script', '-qefc', shlex.join(args),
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


def host_color(data, index):
    """Use the terminal's own OSC reply as the expected screen colour."""
    field = rb'([a-fA-F0-9]{1,4})'
    prefix = b'11' if index is None else b'4;%d' % index
    pattern = re.compile(rb'\x1b\]' + prefix + rb';rgb:' + b'/'.join([field] * 3))
    replies = until('host colour ' + str(index), lambda: pattern.findall(data.read_bytes()))
    return tuple(round(int(c, 16) * 255 / (16 ** len(c) - 1)) for c in replies[-1])


def git_listing(base):
    """A temporary repository with one modified and one untracked file."""
    root = base / 'Project'
    root.mkdir()
    for i in range(64):
        (root / f'file{i:02}.rs').touch()
    env = dict(PATH=os.environ['PATH'], HOME=str(base), GIT_CONFIG_NOSYSTEM='1')
    for args in [('init', '-q'), ('add', '.'),
                 ('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-qm', 'Base')]:
        subprocess.run(['git', *args], cwd=root, env=env, check=True)
    (root / 'file00.rs').write_text('fn main() {}\n')
    (root / 'file00a.rs').touch()
    return root


def pointer_ready(session, data, x, y, step):
    # GTK may consume motion when entering a window or resizing. Wait
    # for an actual report on the child PTY before pressing a button.
    before = data.stat().st_size
    offset = 0

    def reported():
        nonlocal offset
        if b'\x1b[<35;' in data.read_bytes()[before:]:
            return True
        session.xdo('mousemove', '--window', session.win, x - offset, y)
        offset = step - offset
        return False

    until('mouse motion report', reported)


def cropped_icons(name, output, root, points=11):
    """A terminal-cell dropdown should obscure only its own rectangle."""
    folder = root / ('Grid-' + name)
    folder.mkdir()
    for i in range(20):
        (folder / f'Folder-{i:02}').mkdir()
    for i in range(50):
        (folder / f'Document-{i:02}.rs').write_text('fn demo() {}\n')
    sixel = name == 'xterm'
    with terminal(name, output, folder, graphics=sixel, points=points) as (s, data, wire):
        dims = until('terminal metrics', lambda: re.findall(rb'\x1b\[6;(\d+);(\d+)t', data.read_bytes()))
        ch, cw = map(int, dims[-1])
        image = b'\x1bP0;1;0q' if sixel else b'i=300'
        until('folder icons', lambda: wire.read_bytes().count(image) >= 10)
        # Ghostty briefly shows its own dimensions on the initial resize.
        time.sleep(1.35 if name == 'ghostty' else .3)
        s.key('Right', 'Right')
        time.sleep(.3)
        before = s.capture('crop-start')
        left = (before.width % cw) // 2
        top = (before.height % ch) // 2
        # In this viewport the View dropdown ends at column 66. The
        # number of tiles across varies with the host's font metrics.
        def band(shot, start, end, first=4, last=13):
            return shot.crop((left + start*cw, top + first*ch, left + end*cw, top + last*ch)).tobytes()

        if sixel:
            assert b'\x1b_Ga=p,' not in wire.read_bytes()
            assert b'#' in wire.read_bytes().split(image)[-1]
            # Locate the first row from the actual Sixel cursor moves and
            # raster attributes, independently of the editor's grid math.
            rasters = re.findall(rb'\x1b\[(\d+);(\d+)H\x1bP0;1;0q"1;1;(\d+);(\d+)', wire.read_bytes())
            first = sorted(set((int(x)-1, int(w)//cw, int(h)//ch)
                               for y, x, w, h in rasters if int(y) == 5))
            assert len(first) >= 3, first
            start, width, height = first[2]
            icon_box = (left + start*cw, top + 4*ch, left + (start+width)*cw, top + (4+height)*ch)

            def icon(shot):
                return shot.crop(icon_box)

            # The empty side of the parent label repeats the host's true
            # background, even when that RGB is absent from the palette.
            empty = first[0][0]
            assert band(before, empty, empty+1, 4+height, 5+height) == bytes(host_color(data, None)) * (cw*ch)

        mark = wire.stat().st_size
        s.key('alt+v')
        until('menu redraw', lambda: image in wire.read_bytes()[mark:])
        time.sleep(.2)
        opened = s.capture('crop-menu')
        assert band(opened, 42, 57) != band(before, 42, 57), 'dropdown did not open'
        # Kitty's GPU can round a transparent label pixel differently by
        # one channel level when the texture origin moves. Sixel is exact.
        exposed = zip(band(opened, 66, 75), band(before, 66, 75), strict=True)
        assert max(abs(a - b) for a, b in exposed) <= (0 if sixel else 1), 'artwork changed outside dropdown'
        mark = wire.stat().st_size
        s.key('Escape')
        until('restored placements', lambda: image in wire.read_bytes()[mark:])
        time.sleep(.2)
        restored = s.capture('crop-restored')
        assert band(restored, 30, 104, 3, 30) == band(before, 30, 104, 3, 30)

        if sixel:
            # The selected background changes even when its icon does
            # not. Repainting those cells erases the Sixel on XTerm.
            normal = icon(before).tobytes()
            assert len(set(icon(before).getdata())) >= 4
            for focus in ('explorer', 'folder'):
                mark = wire.stat().st_size
                s.key('ctrl+b')
                until('Sixel focus repaint', lambda: wire.read_bytes()[mark:].count(image) >= 2)
                time.sleep(.2)
                focused = s.capture('sixel-focus-' + focus)
                assert len(set(icon(focused).getdata())) >= 4, 'missing icon on focus change'
            assert icon(focused).tobytes() == normal
            # A half-opacity cut icon must survive the Sixel alpha threshold.
            s.key('ctrl+x')
            until('dimmed cut icon', lambda: icon(s.capture()).tobytes() != normal)
            time.sleep(.2)
            cut = s.capture('sixel-cut')
            assert len(set(icon(cut).getdata())) >= 4
            s.key('Escape')
            until('uncut icon', lambda: icon(s.capture()).tobytes() == normal)
            mark = wire.stat().st_size
            s.key('ctrl+2')
            small = image + f'"1;1;{2*cw};{ch}'.encode()
            until('Sixel details', lambda: wire.read_bytes()[mark:].count(small) >= 5)
            s.capture('sixel-details')
            s.key('ctrl+1')
            until('restored grid', lambda: band(s.capture(), 30, 104) == band(before, 30, 104))
            s.key('End')
            until('end of list', lambda: band(s.capture(), 30, 104) != band(before, 30, 104))
            time.sleep(.2)
            s.capture('sixel-bottom')
            s.key('Home', 'Right', 'Right')
            until('grid after scroll', lambda: band(s.capture(), 30, 104, 3, 30) == band(before, 30, 104, 3, 30))
        print(name, f'{points} pt, {cw}×{ch} px', 'clipped folder icons and exact grid restoration passed', flush=True)


def mixed_rows(name, output, path, points=11):
    """Shift a line even the system fallback fonts cannot cover."""
    samples = ["Café e\u0301", "left \U0010fffd right", "漢字 カフェ 中文 한국어",
               "A👨\u200d👩\u200d👧B ❄️", "✓ ← ↑ → ↓", "plain text"]
    lines = [f'Row {i:03} | {samples[i % len(samples)]} | end {i:03}\n' for i in range(90)]
    path.write_text(''.join(lines))
    with terminal(name, output, path, graphics=True, points=points) as (s, data, wire):
        dims = until('cell dimensions', lambda: re.findall(rb'\x1b\[6;(\d+);(\d+)t', data.read_bytes()))
        ch, cw = map(int, dims[-1])
        until('graphics text', lambda: b'i=210' in wire.read_bytes())
        until('pixel mouse', lambda: b'[?1016;1$y' in data.read_bytes())
        pointer_ready(s, data, 9 * cw, 2 * ch + ch // 2, cw)
        s.click(9 * cw, 2 * ch + ch // 2)
        until('second row click', lambda: b'\x1b[<0;' in data.read_bytes())
        zoom = 160 if name == 'kitty' else 100
        tw, th = ((n * zoom + 50) // 100 for n in (cw, ch))
        if zoom != 100:
            s.key(*['ctrl+equal'] * 4)
            until('text zoom', lambda: re.search(rb'i=210\d+,s=\d+,v=%d[,;]' % th, wire.read_bytes()))
        time.sleep(.25)
        pointer_ready(s, data, 28 * cw, 6 * ch, cw)
        mark = wire.stat().st_size
        sent = data.stat().st_size
        s.xdo('click', '5')
        # A fractional scroll moves every placement. The first and
        # last are cropped. There must be no gaps exposing other rows.
        rows = re.compile(rb'\x1b7\x1b\[(\d+);\d+H\x1b_Ga=p,q=2,C=1,i=210\d+,p=(\d+),'
                          rb'x=0,y=(\d+),w=\d+,h=(\d+),X=0,Y=(\d+),z=0')

        def shifted():
            for batch in reversed(wire.read_bytes()[mark:].split(b'\x1b[?2026l')[:-1]):
                placements = [tuple(map(int, args)) for args in rows.findall(batch)]
                if any(crop > 0 for _, _, crop, _, _ in placements):
                    return placements

        # Ghostty can translate a wheel notch to three reports. Derive
        # the expected document line from those reports independently.
        until('wheel report', lambda: b'\x1b[<65;' in data.read_bytes()[sent:])
        time.sleep(.15)
        steps = data.read_bytes()[sent:].count(b'\x1b[<65;')
        top, cropped = divmod(steps * (th // 2), th)
        assert cropped, 'test requires a fractional row'
        places = until('fractional text placements', shifted)
        intervals = sorted(((row - 1) * ch + offset, h, slot)
                           for row, slot, _, h, offset in places)
        assert intervals[0][:2] == (ch, th - cropped), intervals[:2]
        assert all(y + h == nxt for (y, h, _), (nxt, _, _) in zip(intervals, intervals[1:])), intervals
        y, h, slot = intervals[7 - top]
        assert slot == 9 - top and h == th
        pic = s.capture('mixed-scroll')
        assert intervals[-1][0] + intervals[-1][1] >= pic.height - 4 * ch
        last = wire.read_bytes()[mark:]
        assert last.rfind(b'\x1b[?25l') > last.rfind(b'\x1b[?25h')
        # Click the eighth line, whose unsupported symbol used to reveal
        # a different document row, and verify the exact saved bytes.
        s.click(5 * tw + tw // 2, y + h // 2)
        s.type('z')
        s.key('ctrl+s')
        lines[7] = lines[7][:5] + 'z' + lines[7][5:]
        until('mixed-script click and save', lambda: path.read_bytes() == ''.join(lines).encode())
        print(name, f'{points} pt, {cw}×{ch} px', 'mixed-script fractional scroll, caret, mouse and save passed', flush=True)


def document_tracks(name, output, path):
    original = path.read_bytes()
    with terminal(name, output, path, graphics=True) as (s, data, wire):
        dims = until('cell dimensions', lambda: re.findall(rb'\x1b\[6;(\d+);(\d+)t', data.read_bytes()))
        ch, cw = map(int, dims[-1])
        pointer_ready(s, data, 40 * cw, 6 * ch, cw)
        # Text zoom uses pixel coordinates. The table remains on the
        # terminal grid and must keep SGR cell reports throughout.
        if path.suffix == '.txt':
            until('pixel mouse acknowledgement', lambda: b'[?1016;1$y' in data.read_bytes())
        else:
            assert b'\x1b[?1016h' not in wire.read_bytes()
        img = s.capture()
        x = img.width - (cw + img.width % cw) // 2 - 1
        y = img.height - (5 * ch + img.height % ch) // 2
        color = host_color(data, 8)

        def positions(bottom, right):
            shot = s.capture()
            v = [shot.getpixel((x, row)) == color for row in (2 * ch, y - ch)]
            h = [shot.getpixel((col, y)) == color for col in (15 * cw, x - 10 * cw)]
            return v == [not bottom, bottom] and h == [not right, right]

        def drag(start, end):
            pointer_ready(s, data, *start, 1)
            before = data.stat().st_size
            s.xdo('mousedown', 1)
            try:
                until('track press', lambda: b'\x1b[<0;' in data.read_bytes()[before:])
                s.xdo('mousemove', '--window', s.win, *end)
                until('track drag', lambda: b'\x1b[<32;' in data.read_bytes()[before:])
            finally:
                s.xdo('mouseup', 1)

        label = path.suffix.lstrip('.') + '-tracks'
        until('both thumbs at start', lambda: positions(False, False))
        s.capture(label + '-top')
        drag((x, 2 * ch), (x - 8 * cw, y + ch))
        until('vertical thumb at end', lambda: positions(True, False))
        drag((15 * cw, y), (x, 3 * ch))
        until('both thumbs at end', lambda: positions(True, True))
        s.capture(label + '-end')
        s.key('ctrl+Home')
        # A frozen table header can remain selected while the body stays
        # scrolled. Moving into the first data row brings it back into view.
        if path.suffix == '.csv':
            s.key('Down')
        until('keyboard returns to start', lambda: positions(False, False))
    assert path.read_bytes() == original
    print(name, label, 'both graphical tracks and captured drags passed', flush=True)


def folder_controls(name, output, folder, graphics=True):
    prefix = 'full' if graphics else 'cells'
    with terminal(name, output, folder, graphics=graphics) as (s, data, wire):
        # Locate actual placements. The two terminals can have different
        # cell sizes and their sidebar width may change at startup.
        icon = re.compile(rb'\x1b\[(\d+);(\d+)H\x1b_Ga=p,[^;\x1b]*'
                          rb'i=300[24]\d+,p=([23]),c=(\d+),r=(\d+)')
        until('modified and untracked tiles',
              lambda: len({m[2] for m in icon.findall(wire.read_bytes())}) == 2, 8)
        ch, cw = map(int, re.findall(rb'\x1b\[6;(\d+);(\d+)t', data.read_bytes())[-1])
        popup = re.compile(rb'\x1b\[(\d+);(\d+)H\x1b_Ga=p,[^;\x1b]*i=(25\d+),p=200000,c=34,r=3,')

        def point(x, y):
            s.xdo('mousemove', '--window', s.win, x, y)

        def hover(x, y):
            pointer_ready(s, data, x, y, cw)

        hover(60 * cw, 2 * ch)
        time.sleep(.25)  # let any final size report settle before choosing a tile
        ink, modified, untracked, panel, track = [host_color(data, i) for i in (0, 3, 4, 7, 8)]

        def tip(x, y, label):
            start = wire.stat().st_size
            hover(x, y)
            match = until(label, lambda: popup.search(wire.read_bytes()[start:]))
            row, col, ident = map(int, match.groups())
            left, top = (col - 1) * cw, (row - 1) * ch

            def visible():
                shot = s.capture()
                area = shot.crop((left + cw, top + ch, left + 32 * cw, top + 2 * ch))
                colors = {rgb: n for n, rgb in area.getcolors(65536)}
                badge = untracked if label == 'untracked' else modified
                return colors.get(panel, 0) > area.width * area.height // 2 and \
                    colors.get(badge, 0) > 24 and colors.get(ink, 0) > 24

            until('painted ' + label, visible)
            s.capture(prefix + '-' + label)
            hover(60 * cw, 2 * ch)
            until('remove ' + label, lambda: b'd=I,q=2,i=%d' % ident in wire.read_bytes()[start:])

        tiles = {}
        for entry in icon.findall(wire.read_bytes()):
            row, col, slot, w, h = map(int, entry)
            tiles[slot] = ((col - 1) * cw + w * cw * 4 // 5, (row - 1) * ch + h * ch * 4 // 5)
        tip(*tiles[2], 'modified')
        tip(*tiles[3], 'untracked')
        s.key('Right')
        time.sleep(.15)
        s.capture(prefix + '-selected')
        image = s.capture()
        x = image.width - cw // 2 - 1
        top, bottom = 3 * ch, image.height - 4 * ch

        def at_end(end):
            img = s.capture()

            def thumb(y):
                strip = img.crop((img.width - cw - 1, y, img.width - 1, y + 1))
                if graphics:
                    return any(n >= cw // 2 and rgb == track
                               for n, rgb in strip.getcolors())
                # The default terminal palette varies. A block spans the
                # cell, while the vertical line spans one or two pixels.
                return any(n >= cw // 2 and r == g == b and r > 64
                           for n, (r, g, b) in strip.getcolors())

            return [thumb(top), thumb(bottom)] == [not end, end]

        for mode in ('grid', 'details'):
            if mode == 'details':
                s.key('ctrl+2')
                until('details', lambda: b',c=2,r=1\x1b\\' in wire.read_bytes())
                tip(33 * cw + cw // 2, 5 * ch + ch // 2, 'details-tip')
            until('thumb at top of ' + mode, lambda: at_end(False))
            point(x, top)
            s.xdo('mousedown', 1)
            try:
                point(x, bottom)
                until('drag ' + mode + ' thumb to end', lambda: at_end(True))
            finally:
                s.xdo('mouseup', 1)
            s.capture(prefix + '-' + mode + '-bottom')
            s.click(x, ch + ch // 2)
            until('track click at top of ' + mode, lambda: at_end(False))
        print(name, prefix, 'folder scrollbars, Git badges and hover tips passed', flush=True)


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
        # The header shares its last six cells with [-][+]. Measure the
        # actual terminal, then verify replacement *placements* and pixels.
        ch, cw = map(int, re.findall(rb'\x1b\[6;(\d+);(\d+)t', data.read_bytes())[-1])
        cols = s.capture().width // cw
        y = ch + ch // 2
        pointer_ready(s, data, (cols - 3) * cw, y, cw)
        for offset, pixels, label in ((3, 128, 'grid-bigger'), (6, 96, 'grid-smaller')):
            mark = wire.stat().st_size
            s.click((cols - offset) * cw + cw // 2, y)
            pat = rb'i=300\d+,p=\d+,c=%d,r=%d\x1b' % (
                (pixels + cw - 1) // cw, (pixels + ch - 1) // ch)
            until(label, lambda: re.search(pat, wire.read_bytes()[mark:]))
            restored(label)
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
        print(name, 'shared icons, header zoom, selection, details, resize and menu passed', flush=True)
        document(name, s, data, wire)


def settings_sheet(name, output, path):
    with terminal(name, output, path, graphics=True) as (s, data, wire):
        # Ghostty reserves Ctrl+, for the host. File > Settings works on both.
        ch, cw = map(int, until('cell geometry', lambda: re.findall(
            rb'\x1b\[6;(\d+);(\d+)t', data.read_bytes()))[-1])
        surface = re.compile(rb'\x1b\[(\d+);(\d+)H\x1b_Ga=p,[^;\x1b]*'
                             rb'i=239\d+,p=200000,x=0,y=0,w=%d,h=(\d+),' % (85*cw))

        def show(mark, label):
            match = until(label, lambda: surface.search(wire.read_bytes()[mark:]))
            row, col, height = map(int, match.groups())
            assert height >= 18*ch
            return (col-1)*cw, (row-1)*ch

        pointer_ready(s, data, 40*cw, 6*ch, cw)
        mark = wire.stat().st_size
        s.key('alt+f', 't')
        x, y = show(mark, 'graphical Settings')
        panel, accent = host_color(data, 7), host_color(data, 4)
        until('Settings body', lambda: count(s, panel) > 57*26*cw*ch)
        image = s.capture('settings')
        # The auto-indent switch is on, wrap is off. Inactive values have
        # the panel background and only the focused row gets a selection.
        def pixels(row, start, end, color):
            a = image.crop((x+cw*start, y+ch*row, x+cw*end, y+ch*(row+1)))
            return {rgb: n for n, rgb in a.getcolors(65536)}.get(color, 0)

        assert pixels(4, 48, 54, accent) > cw*ch//2
        assert pixels(8, 48, 54, accent) == 0
        assert pixels(7, 42, 54, panel) > 7*cw*ch
        assert pixels(2, 4, 33, accent) > 19*cw*ch
        pointer_ready(s, data, x+51*cw, y+8*ch+ch//2, cw)
        mark = wire.stat().st_size
        s.click(x+51*cw, y+8*ch+ch//2)
        show(mark, 'wrap switch')
        mark = wire.stat().st_size
        s.click(x+48*cw, y+7*ch+ch//2)
        show(mark, 'theme list')
        time.sleep(.15)
        s.capture('settings-list')
        mark = wire.stat().st_size
        s.click(x+10*cw, y+13*ch+ch//2)
        show(mark, 'click Midnight')
        until('Midnight preview', lambda: count(s, (13, 16, 33)) > 30*cw*ch)
        s.key('ctrl+s')
        cfg = Path(s.env['XDG_CONFIG_HOME']) / 'cmedit-rs/config'
        until('saved choices', lambda: cfg.exists() and 'theme = midnight' in cfg.read_text())
        assert 'word-wrap = on' in cfg.read_text()
        print(name, 'Settings switches, dropdown, preview and save passed', flush=True)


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
    img = s.capture('window')
    colors = {color: n for n, color in img.getcolors(65536)}
    assert colors.get(host_color(data, None), 0) > img.width * img.height // 3, 'document background'
    assert colors.get(host_color(data, 4), 0) > img.width * height, 'host menu and status bars'
    assert colors.get(host_color(data, 7), 0) > 40 * width * height, 'dropdown colour'
    s.key('Escape')
    mark = wire.stat().st_size
    if name == 'kitty':
        # This goes to the editor in Kitty. A 200% text zoom should leave
        # the explorer divider visible all the way down the window.
        s.key(*['ctrl+equal'] * 7)
        # A local upload ends its header at the height. Inline data
        # continues with a comma and the chunk flag.
        full = rb'i=210\d+,s=\d+,v=%d[,;]' % (2 * height)
        until('200% editor zoom', lambda: re.search(full, wire.read_bytes()[mark:]))
        time.sleep(.25)
        img = s.capture('zoom')
        y0, y1 = 3 * height, img.height - 5 * height
        line = host_color(data, 8)
        assert any(all(img.getpixel((x, y)) == line for y in range(y0, y1))
                   for x in range(29 * width, 30 * width)), 'truncated explorer on zoom'
    else:
        # Ghostty itself consumes Ctrl+= and changes the terminal cell.
        before = data.stat().st_size
        s.key('ctrl+equal')
        until('font size recheck', lambda: measure.search(data.read_bytes()[before:]))
        height, width = map(int, measure.findall(data.read_bytes())[-1])
        fresh = rb'i=210\d+,s=\d+,v=%d[,;]' % height
        until('recomputed text size', lambda: re.search(fresh, wire.read_bytes()[mark:]))
        mark = wire.stat().st_size
        s.key('alt+f')
        menu = rb'i=239\d+,s=\d+,v=%d[,;]' % height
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
    ap.add_argument('--only', choices=('kitty', 'ghostty', 'xterm'))
    ap.add_argument('--output', type=Path)
    ap.add_argument('--font-sweep', action='store_true',
                    help='check dropdown clipping, fractional scrolling and click-to-edit from 9 to 13 points')
    ap.add_argument('--mouse-cycles', type=int, default=0,
                    help='additional picture/menu/document/Find loops per display mode')
    args = ap.parse_args()
    if not 0 <= args.mouse_cycles <= 100:
        ap.error('--mouse-cycles must be between 0 and 100')
    if args.output:
        args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='cm-art-') as tmp:
        if args.font_sweep:
            for points in range(9, 14):
                directory = Path(tmp) / str(points)
                directory.mkdir()
                output = args.output / f'{points}pt' if args.output else None
                if output:
                    output.mkdir(exist_ok=True)
                for name in ([args.only] if args.only else ['kitty', 'ghostty', 'xterm']):
                    cropped_icons(name, output, directory, points)
                    if name != 'xterm':
                        mixed_rows(name, output, directory / 'mixed.txt', points)
            return
        if args.only == 'xterm':
            cropped_icons('xterm', args.output, Path(tmp))
            return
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
        project = git_listing(Path(tmp))
        tracks = [Path(tmp) / 'tracks.txt', Path(tmp) / 'tracks.csv']
        for path in tracks:
            sep = ',' if path.suffix == '.csv' else ' '
            path.write_text(''.join(f'Row {i:04d}' + (sep + 'sample field') * 25 + '\n'
                                    for i in range(1, 281)))
        for name in ([args.only] if args.only else ['kitty', 'ghostty']):
            cropped_icons(name, args.output, Path(tmp))
            grid(name, args.output, folder)
            settings_sheet(name, args.output, folder / 'notes.md')
            mixed_rows(name, args.output, Path(tmp) / 'mixed.txt')
            for path in tracks:
                document_tracks(name, args.output, path)
            for graphics in (False, True):
                folder_controls(name, args.output, project, graphics)
                picture(name, args.output, source, graphics, args.mouse_cycles)
            pages(name, args.output, documents)


if __name__ == '__main__':
    main()
