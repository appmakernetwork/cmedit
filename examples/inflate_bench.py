"""Prepare local fixtures and compare release inflate_bench binaries on Linux."""
import argparse
import io
import os
from pathlib import Path
import random
import re
import statistics
import struct
import subprocess
import tempfile
import zipfile
import zlib


def fixtures():
    with zipfile.ZipFile("tests/data/docx/packages.zip") as outer:
        for name in outer.namelist():
            data = outer.read(name)
            if not zipfile.is_zipfile(io.BytesIO(data)):
                continue
            with zipfile.ZipFile(io.BytesIO(data)) as doc:
                for entry in doc.infolist():
                    if entry.compress_type == zipfile.ZIP_DEFLATED:
                        pos = entry.header_offset
                        n, m = struct.unpack_from("<HH", data, pos + 26)
                        pos += 30 + n + m
                        case = "docx-large" if entry.file_size > 16 << 20 else "docx"
                        yield case, data[pos:pos + entry.compress_size], entry.file_size
    for path in sorted(Path("assets").glob("*.deflate")):
        yield "fonts", path.read_bytes(), 256 << 10
    for path in sorted(Path("tests/fixtures/images").glob("*.png")):
        if path.name == "rgb.png":  # Recovery fixture, deliberately missing checksums.
            continue
        data = path.read_bytes()
        pos = 8
        chunks = []
        while pos < len(data):
            length, tag = struct.unpack_from(">I4s", data, pos)
            if tag == b"IDAT":
                chunks.append(data[pos + 8:pos + 8 + length])
            pos += length + 12
        yield "png", b"".join(chunks), None
    # The render PDFs have unfiltered streams. Compress those payloads and
    # include the actual FlateDecode streams of the two Ghostscript PDFs.
    for folder in ("data/pdf_render", "fixtures/fuzz"):
        for path in sorted(Path("tests", folder).glob("*.pdf")):
            for match in re.finditer(rb"(?<!end)stream\r?\n(.*?)\r?\n?endstream", path.read_bytes(), re.S):
                data = match[1]
                if folder == "data/pdf_render":
                    data = zlib.compress(data)
                else:
                    dec = zlib.decompressobj()
                    try:
                        dec.decompress(data)
                    except zlib.error:
                        continue
                    if not dec.eof:
                        continue
                    data = data[:len(data) - len(dec.unused_data)]
                yield "pdf", data, 64 << 20
    lines = (f"{i:06d} read page {i % 127} of document {i % 331} in {i * 31 % 499} ms\n".encode()
             for i in range(250_000))
    yield "text", zlib.compress(b"".join(lines)), None
    yield "runs", zlib.compress(b"A" * (20 << 20)), None
    # Short literals without matches, and mostly stored blocks.
    rng = random.Random(17)
    small = rng.randbytes(2 << 20).translate(bytes(i & 15 for i in range(256)))
    yield "nibbles", zlib.compress(small), None
    enc = zlib.compressobj(strategy=zlib.Z_HUFFMAN_ONLY)
    yield "literals", enc.compress(small) + enc.flush(), None
    yield "stored", zlib.compress(rng.randbytes(2 << 20)), None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", nargs="+")
    parser.add_argument("--runs", type=int, default=7)
    parser.add_argument("--ms", type=int, default=150)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, HOME=tmp, XDG_CONFIG_HOME=tmp, XDG_CACHE_HOME=tmp)
        groups = {}
        for name, data, limit in fixtures():
            plain = zlib.decompress(data, -15 if name in ("fonts", "docx", "docx-large") else 15)
            count, total = groups.get(name, (0, 0))
            groups[name] = count + 1, total + len(plain)
            with (Path(tmp) / name).open("ab") as out:
                out.write(struct.pack("<4I", len(data), len(plain), limit or len(plain), zlib.crc32(plain)))
                out.write(data)
        print("case streams bytes binary median_MB/s peak_KiB output_capacity")
        for name, (count, total) in groups.items():
            samples = {exe: [] for exe in args.binary}
            for i in range(args.runs):
                for exe in args.binary[::1 if i % 2 == 0 else -1]:
                    line = subprocess.check_output([exe, Path(tmp) / name, name, str(args.ms)], env=env)
                    samples[exe].append(list(map(float, line.split())))
            for exe, rows in samples.items():
                rate, peak, cap = map(statistics.median, zip(*rows))
                print(name, count, total, Path(exe).name, round(rate, 2), int(peak), int(cap), flush=True)


if __name__ == "__main__":
    main()
