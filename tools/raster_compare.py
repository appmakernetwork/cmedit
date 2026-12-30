"""Validate the change in scan conversion between the two release builds.

Each binary must still produce one exact pixel hash across every run.
Compare the actual preflight frames on white and black. Hidden RGB bytes
under transparent edges can change even when the displayed pixels agree.
"""
import hashlib

from PIL import Image, ImageChops, ImageStat


def digest(pic):
    return hashlib.sha256(pic.tobytes()).hexdigest()


def compare(before, current):
    if current.mode != "RGBA" or before.mode != "RGBA" or current.size != before.size:
        raise ValueError("different raster dimensions or channels")
    record = dict(width=before.width, height=before.height, before=digest(before),
                  current=digest(current), alpha_max=ImageChops.difference(
                      before.getchannel("A"), current.getchannel("A")).getextrema()[1])
    for label, level in (("white", 255), ("black", 0)):
        def matte(pic):
            out = Image.new("RGB", pic.size, (level,)*3)
            out.paste(pic, mask=pic.getchannel("A"))
            return out
        stat = ImageStat.Stat(ImageChops.difference(matte(before), matte(current)))
        record[label] = dict(total=int(sum(stat.sum)), maximum=max(hi for _, hi in stat.extrema))
    return record


def check(record, size, before, current, *, scaled):
    """Bound every channel and the mean error. Store integer sums to avoid rounding."""
    if not record or [record["width"], record["height"]] != list(size) or min(size) <= 0:
        raise ValueError("missing raster comparison or different size")
    if (record["before"], record["current"]) != (before, current):
        raise ValueError("different raster comparison hashes")
    # At native resolution the opaque curves fixture permits two levels
    # per RGB channel, mean <= 0.04 and no alpha changes. The PTY has
    # smaller features and transparent edges at non-integral zoom.
    peak, hundredths, alpha = (16, 8, 6) if scaled else (2, 4, 0)
    if not 0 <= record["alpha_max"] <= alpha:
        raise ValueError("antialiasing changed alpha too far")
    for bg in ("white", "black"):
        diff = record[bg]
        if (not 0 <= diff["maximum"] <= peak or
                not 0 <= 100*diff["total"] <= hundredths*3*size[0]*size[1]):
            raise ValueError(f"antialiasing exceeds the {bg} background limit")
