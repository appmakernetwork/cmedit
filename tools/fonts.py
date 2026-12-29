#!/usr/bin/env python3
"""Build the embedded CMeDit faces from fontgen/ and check or import them.

    python3 tools/fonts.py            # rebuild, compare with assets/ (exit 1 if they differ)
    python3 tools/fonts.py --write    # rebuild and replace the files in assets/

The editor embeds nine faces: Fine, Mono and Sans Regular as TrueType files,
and Fine and Mono Bold, Italic and BoldItalic as raw Deflate streams that it
inflates on first use. All nine come from this repository's fontgen. The
build is byte-reproducible: SOURCE_DATE_EPOCH fixes the head dates, and
nothing else depends on the clock or on hash order. Bump EPOCH when the
glyphs change so the dates say when. Streams are compared after inflating,
so a different zlib cannot fail the check.
"""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import zlib

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / 'target' / 'fontgen'
ASSETS = ROOT / 'assets'
EPOCH = 1797465600            # 2026-12-17: stroke joins, accents and Bold corners
REGULAR = ['CMeDitFine-Regular.ttf', 'CMeDitMono-Regular.ttf', 'CMeDitSans-Regular.ttf']
STYLES = ['CMeDit%s-%s.ttf' % (family, style) for family in ('Fine', 'Mono')
          for style in ('Bold', 'Italic', 'BoldItalic')]


def build():
    env = dict(os.environ, SOURCE_DATE_EPOCH=str(EPOCH))
    env.pop('CMEDIT_FONT_WEIGHT', None)
    subprocess.run([sys.executable, '-B', str(ROOT / 'fontgen' / 'build.py'), '--no-sheets',
                    '--out', str(OUT)], env=env, check=True, stdout=subprocess.DEVNULL)


def deflate(data):
    z = zlib.compressobj(9, zlib.DEFLATED, -15)
    return z.compress(data) + z.flush()


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--write', action='store_true', help='replace the faces in assets/')
    args = parser.parse_args()
    build()
    changed = []
    for name in REGULAR + STYLES:
        built = (OUT / name).read_bytes()
        stream = name in STYLES
        target = ASSETS / (name + '.deflate' if stream else name)
        current = target.read_bytes() if target.is_file() else None
        if current is not None and stream:
            current = zlib.decompress(current, -15)
        if current != built:
            changed.append(target.name)
            if args.write:
                target.write_bytes(deflate(built) if stream else built)
        print(hashlib.sha256(built).hexdigest(), name)
    if changed and not args.write:
        raise SystemExit('embedded fonts differ from fontgen: ' + ', '.join(changed)
                         + '\nrun make fonts to rebuild them')
    print('%d faces checked, %d updated' % (len(REGULAR + STYLES), len(changed) if args.write else 0))


if __name__ == '__main__':
    main()
