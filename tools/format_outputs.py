"""Untimed semantic checks for the release comparison, independent of CMeDit."""
import csv
import hashlib
import io
import math
import re
import subprocess
from zipfile import ZipFile

from PIL import Image, ImageChops, ImageSequence, ImageStat, JpegImagePlugin


def require(ok, why):
    if not ok:
        raise ValueError(why)


def pam(data):
    """Pillow reads P5 and P6. djxl and dwebp also emit P7 with optional alpha."""
    fields, body = data.split(b"ENDHDR\n", 1)
    meta = dict(line.split() for line in fields.splitlines()[1:])
    size = int(meta[b"WIDTH"]), int(meta[b"HEIGHT"])
    depth = int(meta[b"DEPTH"])
    require(meta[b"MAXVAL"] == b"255" and len(body) == size[0]*size[1]*depth, "invalid PAM")
    return Image.frombytes({3: "RGB", 4: "RGBA"}[depth], size, body).convert("RGBA")


def pixels(actual, reference, tolerance):
    require(actual.size == reference.size, f"expected {reference.size}, received {actual.size}")
    diff = ImageChops.difference(reference, actual)
    stats = ImageStat.Stat(diff)
    require(stats.extrema[3][1] == 0, "alpha differs")
    mae = sum(stats.mean[:3])/3
    mse = sum(v*v for v in stats.rms[:3])/3
    require(mae <= tolerance, f"RGB mean absolute error {mae:.4f} > {tolerance}")
    return dict(width=actual.width, height=actual.height, max_error=max(hi for lo, hi in stats.extrema),
                mean_error=round(mae, 6), psnr_db=round(10*math.log10(255**2/mse), 4) if mse else None)


def image_check(case, path, program, output, env):
    """The input is the oracle for lossless encoders and original GIF frames."""
    if case.op == "frames":
        with Image.open(path) as image:
            ref = hashlib.sha256()
            for frame in ImageSequence.Iterator(image):
                ref.update(frame.convert("RGBA").tobytes())
            require(ref.digest() == hashlib.sha256(output).digest(), "GIF composites differ")
            require(image.n_frames == 24, "incomplete GIF")
            return dict(width=image.width, height=image.height, frames=24, exact=True)

    def reference(cmd):
        return subprocess.check_output(cmd, stdin=subprocess.DEVNULL, env=env, cwd=path.parent,
                                       timeout=90)

    limit = 0
    if case.key == "curves":
        expected = Image.open(io.BytesIO(reference(["resvg", path.name, "-c"]))).convert("RGBA")
        limit = 5
    elif case.op in ("pdf", "svg"):
        expected = Image.open(path.with_name("chart.expected.png")).convert("RGBA")
        limit = 1
    elif case.key in ("jxl", "jxl-large"):
        expected = pam(reference(["djxl", path.name, "-", "--output_format=pam",
                                  "--bits_per_sample=8", "--num_threads=1", "--quiet"]))
        limit = 1
    elif case.key == "jpeg-preview":
        with Image.open(path) as image:
            image.draft("RGB", (2048, 1280))
            require(image.size == (2048, 1280), "wrong JPEG preview dimensions")
            expected = image.convert("RGBA")
    elif path.suffix == ".jxl":
        expected = Image.open(path.with_name(path.stem.split("-")[0]+".png")).convert("RGBA")
    else:
        expected = Image.open(path).convert("RGBA")
        if case.op == "jpeg":
            limit = 12

    if case.op in ("rgba", "full") and program in ("before", "current", "magick"):
        require(len(output) == expected.width*expected.height*4, "wrong raw RGBA length")
        actual = Image.frombytes("RGBA", expected.size, output)
    elif output.startswith(b"P7\n"):
        actual = pam(output)
    else:
        with Image.open(io.BytesIO(output)) as image:
            if case.op == "jpeg":
                require(image.format == "JPEG" and JpegImagePlugin.get_sampling(image) == 0,
                        "expected 4:4:4 JPEG")
            elif case.op not in ("rgba", "full"):
                require(image.format == "PNG", "expected PNG")
            actual = image.convert("RGBA")
    info = pixels(actual, expected, limit)
    if case.op in ("png", "svg", "pdf"):
        info["rgba_sha256"] = hashlib.sha256(actual.tobytes()).hexdigest()
    if limit == 1:
        require(info["max_error"] <= 2, "unexpected pixel error")
    return info


def listing(path, program, output):
    with ZipFile(path) as archive:
        expected = {entry.filename: entry.file_size for entry in archive.infolist()}
    rows = []
    for line in output.decode().splitlines():
        if program == "unzip":
            fields = line.split()
            if len(fields) == 4 and fields[-1].endswith(".txt"):
                rows.append((fields[-1], int(fields[0])))
        elif match := re.search(r"[└├]── (\S+)\s+(\d+)(?: B\s|\.)", line):
            name, size = match.groups()
            if name.startswith("year-"):
                year = name
            elif name.startswith("area-"):
                area = name
            else:
                rows.append((year + area + name, int(size)))
    require(len(rows) == len(expected) and dict(rows) == expected, "ZIP paths or sizes differ")
    return {"files": len(rows)}


def validate(case, folder, program, result, log, env):
    path = folder/case.file
    output = result.read_bytes()
    if case.category in ("Decode", "Render", "Export"):
        return image_check(case, path, program, output, env)
    if case.key in ("utf8", "short-lines"):
        require(output == path.read_bytes(), "plain UTF-8 text changed")
        return {"exact": True}
    if case.category == "Read text":
        words = (folder/"prose.expected").read_text(encoding="utf-8").split()
        text = output.decode("utf-8-sig")
        if program == "unrtf":
            # UnRTF prints its version and font count before a separator.
            header, sep, text = text.partition("\n-----------------\n")
            require(sep and "UnRTF" in header and len(header) < 300, "unexpected UnRTF banner")
        require(words == text.split(), "document words differ")
        return {"words": len(words)}
    if path.suffix in (".ods", ".xlsx"):
        with path.with_suffix(".expected").open(encoding="utf-8", newline="") as f:
            expected = list(csv.reader(f))
        actual = list(csv.reader(io.StringIO(output.decode("utf-8-sig"), newline="")))
        require(actual == expected, "spreadsheet cells differ")
        if case.key == "formula" and program in ("before", "current"):
            require(b"24000 formulas computed" in log, "calculation incomplete")
        if case.sheet == 3:
            require(b"sheet 3 of 6" in log and b"50000 formulas computed, 94000 not computed" in log,
                    "unexpected formula limit or sheet")
        return dict(rows=len(actual), cells=sum(map(len, actual)))
    if case.key == "list":
        return listing(path, program, output)
    if case.op == "unpack":
        expected = path.with_suffix(".expected").read_bytes()
    elif case.op in ("count", "table"):
        expected = b"432000\n" if case.op == "count" else b"432000 6\n"
    else:
        expected = (folder/"orders.expected").read_bytes()*24
    require(output == expected, "output bytes differ")
    return {"exact": True}
