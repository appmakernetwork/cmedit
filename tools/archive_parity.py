"""Compare generated ZIP directory listings through the two release commands."""
import difflib
import io
import os
from pathlib import Path
import random
import struct
import subprocess
import sys
import tempfile
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED, ZIP_STORED

ROOT = Path(__file__).resolve().parents[1]
REF = Path(os.environ.get("REFERENCE", ROOT.parent/"cmedit-haskell")).resolve()


def build(names, seed, comment=b""):
    rng = random.Random(seed)
    data = io.BytesIO()
    with ZipFile(data, "w") as z:
        z.comment = comment
        for name in names:
            info = ZipInfo(name, (rng.randrange(1980, 2070), rng.randrange(1,13), rng.randrange(1,28),
                                  rng.randrange(24), rng.randrange(60), rng.randrange(60)))
            info.compress_type = rng.choice([ZIP_DEFLATED, ZIP_STORED])
            content = b"" if name.endswith("/") else b"hello world\n" * rng.choice([0, 1, 70, 299])
            z.writestr(info, content)
    return bytearray(data.getvalue())


def entries(data):
    pos = data.index(b"PK\x01\x02")
    while data[pos:pos+4] == b"PK\x01\x02":
        yield pos
        pos += 46 + sum(struct.unpack_from("<HHH", data, pos+28))


def cases(n):
    yield build([],0)
    yield build(["README.md", "src/", "src/main.hs", "src/util/One.hs", "src/util/Two.hs"], 2, b"test")
    yield build(["a/", "A/", "B/", "B/c/a", "A/b", "Ā😀/test", "A", "Q"], 8)
    yield build(["wide/字界.txt", "icons/🌐.png", "a\tb.txt", "e\u0301.cx", "nul\u001b[31m.txt"],
                2, b"one\r\ntwo \x1b]2;unsafe\x07")
    data = build(["dos", "file", "hidden", "zstd", "unknown"], 19)
    for i, pos in enumerate(entries(data)):
        struct.pack_into("<H", data, pos+8, i%2)
        struct.pack_into("<H", data, pos+10, [0,99,12,93,535][i])
        struct.pack_into("<I", data, pos+12, 0)
        if i == 0:
            struct.pack_into("<I", data, pos+24, 0)
            struct.pack_into("<I", data, pos+38, 0x10)
    yield data
    # Legacy CP437 filename and deliberately unreadable payload. Neither
    # reader should need a working decompressor to list the entry.
    data = build(["cafe.txt"],2)
    pos = next(entries(data))
    data[pos+49] = 0x82
    data[0:pos] = b"PK\x03\x04" + b"\x00"*(pos-4)
    yield data
    data = build(["one", "two"], 1)
    # ZIP64 locator and end record supersede the 32-bit fields.
    end = data.rindex(b"PK\x05\x06")
    size, start = struct.unpack_from("<II", data, end+12)
    wide = struct.pack("<IQHHIIQQQQ", 0x06064b50, 44, 45, 45, 0, 0, 2, 2, size, start)
    locator = struct.pack("<IIQI", 0x07064b50, 0, end, 1)
    yield data[:end] + wide + locator + data[end:]
    yield build(["test"],7,b"comment") + b"extra"
    yield build(["stored/inner", "B", "a"], 1, b"PK\x05\x06 plus embedded bytes inside comment")
    rng = random.Random(8462026)
    for i in range(n):
        names = []
        for j in range(rng.randint(1,32)):
            parts = [rng.choice(["lib","build","tests","Ω","LIB","a","A","files","新規","🌐"])
                     for _ in range(rng.randrange(6))]
            base = rng.choice(["part ", "f", "example", "doc", "b", "α", "中", "⭐", "é", "data"])
            suffix = rng.choice([".hs", ".rs", "", ".zip", ".txt", ".toml", "/"])
            names.append("/".join(parts+[base+str(j)+suffix]))
        yield build(names,i, rng.choice([b"",b"ordinary archive",b"words\r\nfile"]))


def main():
    with tempfile.TemporaryDirectory(prefix="cmedit-archive-") as d:
        folder = Path(d)
        env = {"HOME": d,"XDG_CONFIG_HOME": d,"XDG_CACHE_HOME": d,"LANG":"C.UTF-8","PATH":os.defpath}
        paths = []
        for i, data in enumerate(cases(int(sys.argv[1]) if len(sys.argv)>1 else 60)):
            p = folder / f"archive-{i:05}.zip"
            p.write_bytes(data)
            paths.append(p)
        def read(binary, group):
            return subprocess.check_output([binary,"--convert",*group],env=env,cwd=d,
                                           stderr=subprocess.PIPE,stdin=subprocess.DEVNULL)
        count = 0
        for start in range(0,len(paths),100):
            group = paths[start:start+100]
            reference, rust = (read(binary,group) for binary in [REF/"cmedit",ROOT/"cmedit"])
            if reference != rust:
                diff = difflib.unified_diff(reference.decode().splitlines(True),rust.decode().splitlines(True),
                                            fromfile="Haskell",tofile="Rust",n=2)
                raise SystemExit("".join(diff)[:2000])
            count += len(rust)
        print(f"ZIP parity: {len(paths)} archives, {count:,} identical listing bytes")


if __name__ == "__main__":
    main()
