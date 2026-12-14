#!/usr/bin/env python3
"""Extract CMeDit's embedded Deflate streams and verify the raw font digests."""
import hashlib
import os
from pathlib import Path
import re
import zlib

ROOT = Path(__file__).resolve().parents[1]
SRC = Path(os.environ.get('REFERENCE', ROOT.parent / 'cmedit')) / 'src/Cmedit'


def streams():
    for family in ('Fine', 'Mono'):
        data = (SRC / f'Font{family}StylesData.hs').read_text()
        parts = re.findall(
            r'-- \| (CMeDit\w+-\w+\.ttf): (\d+) bytes raw \((\d+) bytes deflated\), sha256 (\w+)\.'
            r'.*?unsafePackAddressLen \d+ "(.*?)"#', data, flags=re.S)
        assert len(parts) == 3
        for name, size, length, digest, literal in parts:
            literal = literal.replace('\\\n  \\', '')
            stream = bytearray()
            for t in re.finditer(r'\\x([0-9a-f]+)|\\&|([^\\])', literal):
                if t[1]:
                    stream.append(int(t[1], 16))
                elif t[2]:
                    stream.append(ord(t[2]))
            assert len(stream) == int(length)
            raw = zlib.decompress(stream, -15)
            assert len(raw) == int(size)
            assert hashlib.sha256(raw).hexdigest() == digest
            yield name, bytes(stream), digest


if __name__ == '__main__':
    for name, stream, digest in streams():
        (ROOT / 'assets' / (name + '.deflate')).write_bytes(stream)
        print(digest, name)
