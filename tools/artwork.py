#!/usr/bin/env python3
"""Check or copy CMeDit's embedded artwork. Ordinary builds never run this."""
import argparse
import base64
import os
from pathlib import Path
import re
import subprocess
import tempfile
import zlib

from font_styles import streams

ROOT = Path(__file__).resolve().parents[1]
REFERENCE = Path(os.environ.get('REFERENCE', ROOT.parent / 'cmedit')).resolve()
SRC = REFERENCE / 'src' / 'Cmedit'
BUILD = ROOT / 'target' / 'artwork-export'
EXE = BUILD / 'artwork'


def exporter():
    BUILD.mkdir(parents=True, exist_ok=True)
    # Keep the original iconSvg implementation and its private tables together.
    # Expose the local SVG used by badgeImage in this build directory only.
    source = (SRC / 'Icons.hs').read_text()
    source = re.sub(r'module Cmedit\.Icons\b.*?\) where', 'module ArtworkSource where',
                    source, count=1, flags=re.S)
    badge = source.split('badgeImage mc col d\n', 1)[1].split('\n\n', 1)[0]
    tail = badge[badge.index('  where\n'):]
    source += '\nbadgeSource mc col = BC.pack svg\n' + tail + '\n'
    mod = BUILD / 'ArtworkSource.hs'
    if not mod.exists() or mod.read_text() != source:
        mod.write_text(source)
    subprocess.run(['ghc', '--make', '-O0', '-j4', '-v0', '-outputdir', BUILD, '-o', EXE,
                    '-i' + str(BUILD), '-i' + str(SRC.parent),
                    '-i' + str(REFERENCE / 'platform/posix'),
                    '-XLambdaCase', '-XOverloadedStrings', '-XBangPatterns', '-XTupleSections',
                    '-XScopedTypeVariables', '-XMultiWayIf', '-XRecordWildCards',
                    '-XNamedFieldPuns', ROOT / 'tools/Artwork.hs'], check=True)


def extract(out):
    (out / 'icons').mkdir()
    (out / 'badges').mkdir()
    subprocess.run([EXE, 'export', out], check=True)
    atlas = (SRC / 'Workshop.hs').read_text().split('atlas = "', 1)[1].split('"', 1)[0]
    png = base64.b64decode(re.sub(r'\\\s+\\', '', atlas), validate=True)
    if png[:8] != b'\x89PNG\r\n\x1a\n' or png[16:24] != b'\0\0\1 \0\0\0\x90':
        raise ValueError('expected the 288 x 144 Workshop atlas')
    (out / 'workshop.png').write_bytes(png)
    for name, stream, _ in streams():
        raw = out / name
        if zlib.decompress(stream, -15) != raw.read_bytes():
            raise ValueError('font stream differs from embedded bytes: ' + name)
        raw.unlink()
        (out / (name + '.deflate')).write_bytes(stream)
    # Only the annotation Sans face comes from fontgen/out. Its files may
    # be absent in a fresh checkout. The editor embeds Fine and Mono itself.
    sans = REFERENCE / 'fontgen/out/CMeDitSans-Regular.ttf'
    if sans.is_file():
        (out / sans.name).write_bytes(sans.read_bytes())
    return {p.relative_to(out): p.read_bytes() for p in out.rglob('*') if p.is_file()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--write', action='store_true', help='refresh vendored files')
    parser.add_argument('--reference', type=Path, help='also export test rasters and names')
    args = parser.parse_args()
    exporter()
    with tempfile.TemporaryDirectory(dir=BUILD) as temp:
        files = extract(Path(temp))
    changed = []
    for name, contents in sorted(files.items()):
        target = ROOT / 'assets' / name
        if not target.is_file() or target.read_bytes() != contents:
            changed.append(name)
            if args.write:
                target.parent.mkdir(exist_ok=True)
                target.write_bytes(contents)
    if changed and not args.write:
        raise SystemExit('CMeDit artwork differs: ' + ', '.join(map(str, changed)))
    print(f'{len(files)} original assets and tables checked, {len(changed)} updated')
    if args.reference:
        args.reference.mkdir(parents=True, exist_ok=True)
        subprocess.run([EXE, 'reference', args.reference], check=True)


if __name__ == '__main__':
    main()
