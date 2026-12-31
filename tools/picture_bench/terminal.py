#!/usr/bin/env python3
"""Compare complete pictures on real Linux PTYs, including a paced reader."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

from PIL import Image

from fixtures import HERE, ROOT, generate
from render import errors, host, version
from format_bench import BASE, PHOTO, digest, environment, source_hash
from format_fixtures import rasters
from format_outputs import pam
import image_open
import ssh_link

SVG = ("calculator", "graph", "chart", "curves", "vary", "waves", "radial", "grid",
       "joy", "moonlight", "blur", "shadow", "applet", "rules", "shadows", "serbian")
PHOTOS = ("photo-420.jpg", "photo-prog.jpg", "large.jpg", "photo.png", "screen.png", "large.png")
CASES = (*SVG, *PHOTOS)
COLUMNS = ("display_ms", "peak_mib", "bytes", "cpu_ms", "preview_ms", "preview_bytes")


class Pacer:
    """Serialise PTY reads at a fixed bit rate. Idle time earns no future credit."""
    def __init__(self, mbps):
        self.ns_per_byte = 8000/mbps
        self.due = 0

    def __call__(self, count):
        now = time.perf_counter_ns()
        # Allow up to 0.25 ms of scheduler overshoot on successive reads.
        if now - self.due > 250_000:
            self.due = now
        self.due += round(count*self.ns_per_byte)
        if self.due > now:
            time.sleep((self.due-now)/1e9)


def summary(data):
    result = {}
    for name, values in zip(COLUMNS, zip(*data, strict=True), strict=True):
        seen = [x for x in values if x is not None]
        result[name] = round(statistics.median(seen), 5) if seen else None
        if name == "display_ms":
            lo, _, hi = statistics.quantiles(seen, n=4, method="inclusive")
            result.update(q1_ms=round(lo, 5), q3_ms=round(hi, 5))
        elif name == "preview_ms":
            result["previews"] = len(seen)
    return result


def fitted(svgcheck, src):
    """Render the exact graphics viewport and collect warnings and skipped work."""
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        shutil.copyfile(src, folder/"view.svg")
        job = "view.svg 119 37 view.pam viewport\n"
        proc = subprocess.run([svgcheck], text=True, check=True, capture_output=True,
                              env=environment(folder), cwd=folder, input=job, timeout=30)
        fields = proc.stdout.strip().split(maxsplit=4)
        if len(fields) != 5 or fields[0] != "OK":
            raise ValueError(f"invalid fitted {src.name} {fields}")
        return pam((folder/"view.pam").read_bytes()), fields[4]


def viewport(svgcheck, src):
    expected, warnings = fitted(svgcheck, src)
    if warnings != "-":
        raise ValueError(f"incomplete fitted {src.name} {warnings}")
    return expected


def content(pic):
    """Ignore at most one cell of transparent right/bottom packing in the diagnostic."""
    box = pic.getchannel("A").getbbox()
    if box and box[:2] == (0, 0) and pic.width-box[2] < 8 and pic.height-box[3] < 16:
        return pic.crop(box)
    return pic


def thumbnail(pic, target):
    # Different viewers use different pixel sizes. This is a diagnostic
    # for large content differences, independent of the native PNG check.
    if pic.width*pic.height <= 1:
        raise ValueError("invalid display size")
    return pic.resize(target, Image.Resampling.BOX)


def commands(bins, mode, cpus):
    flags = image_open.options("cells" if mode == "cells" else "kitty", cpus)
    # Fit the same available area even when the source is a tiny vector icon.
    flags["timg"].append("-U")
    rows = []
    for name, exe in bins.items():
        if name in ("current", "before"):
            if mode == "cells":
                rows.append((name, exe, [], "cells", True))
            else:
                if mode == "kitty":
                    rows.append((name, exe, [], "kitty", True))
                rows.append((name+"-zlib", exe, [], "zlib", True))
        else:
            rows.append((name, exe, flags[name], "cells" if mode == "cells" else "kitty", False))
    return rows


def exercise(row, source, items, launcher, runs, index, rate, link):
    pictures = {}
    for i in range(-1, runs):
        first = (index+i) % len(items)
        for name, exe, flags, mode, editor in items[first:]+items[:first]:
            capture = [] if i < 0 and mode != "cells" else None
            info = {}
            try:
                measured, shape = image_open.sample(exe, flags, source, mode, editor, launcher,
                                                    capture, info, Pacer(rate) if rate and not link else None,
                                                    link)
            except Exception as exc:
                raise ValueError(f"{row['id']} {name} {mode} round {i}") from exc
            if capture:
                pictures[name] = capture[0]
            if mode != "cells":
                shape["encoding"] = info["encoding"]
            record = row["tools"].setdefault(name, dict(first=shape, samples=[]))
            if record["first"] != shape:
                raise ValueError(f"unstable {row['id']} {name} {record['first']} vs {shape}")
            if i >= 0:
                ms, peak, _ = measured
                record["samples"].append([round(ms, 6), peak, info["frame_bytes"],
                                          info["cpu_us"]/1000, info.get("preview_ms"),
                                          info.get("preview_bytes")])
    for record in row["tools"].values():
        record["median"] = summary(record["samples"])
    return pictures


def compare(row, pictures, path, svgcheck, before_svgcheck):
    if not pictures:
        return
    actual = pictures["current-zlib"]
    if row["id"] in SVG:
        expected = viewport(svgcheck, path)
        if actual.size != expected.size or actual.tobytes() != expected.tobytes():
            raise ValueError(f"terminal differs from complete fitted render on {row['id']}")
        row["checked_view"] = hashlib.sha256(expected.tobytes()).hexdigest()
        old, row["before_notes"] = fitted(before_svgcheck, path)
        before = pictures["before-zlib"]
        if before.size != old.size or before.tobytes() != old.tobytes():
            raise ValueError(f"previous editor differs from its own fitted render on {row['id']}")
        row["before_view"] = hashlib.sha256(old.tobytes()).hexdigest()
    for k in ("current", "before"):
        if k in pictures and (pictures[k].size != pictures[k+"-zlib"].size or
                              pictures[k].tobytes() != pictures[k+"-zlib"].tobytes()):
            raise ValueError(f"compression changed {row['id']} in {k}")
    if row["id"] in PHOTOS and pictures["before-zlib"].tobytes() != actual.tobytes():
        raise ValueError(f"changed raster picture for {path.name}")
    target = tuple(max(1,round(k*128/max(actual.size))) for k in actual.size)
    visible = {k: content(v) for k, v in pictures.items()}
    row["content_sizes"] = {k: list(v.size) for k, v in visible.items()}
    small = thumbnail(visible["current-zlib"], target)
    row["thumbnail"] = {name: errors(thumbnail(visible[name], target), small)
                        for name in ("before-zlib", "chafa", "timg")}


def check(report):
    n = report["runs"]
    if n < 2 or not report["rows"] or list(report["columns"]) != list(COLUMNS):
        raise ValueError("invalid terminal trials")
    seen = set()
    modes = {"paced"} if report["mbps"] else {"kitty", "cells"}
    if set(report["flags"]) != modes:
        raise ValueError("inconsistent transport modes")
    for mode, flags in report["flags"].items():
        items = commands(dict.fromkeys(("before", "current", "chafa", "timg")), mode, len(report["cpus"]))
        if flags != {k:dict(args=f, reply=r) for k, _, f, r, _ in items}:
            raise ValueError("inconsistent terminal comparison settings")
    for row in report["rows"]:
        key = row["id"], row["mode"]
        if key in seen or key[0] not in CASES or row["sha256"] != report["inputs"][key[0]]:
            raise ValueError(f"invalid terminal input {key}")
        seen.add(key)
        if set(row["tools"]) != set(report["flags"][row["mode"]]):
            raise ValueError("missing terminal program")
        for tool in row["tools"].values():
            samples = tool["samples"]
            if len(samples) != n or summary(samples) != tool["median"]:
                raise ValueError("inconsistent terminal median")
            for ms, peak, count, cpu, preview, through in samples:
                if (min(ms, peak, count, cpu) <= 0 or (preview is None) != (through is None)
                        or preview is not None and (not 0 < preview <= ms or not 0 < through <= count)
                        or count < tool["first"].get("wire_bytes", 0)
                        or report["mbps"] and not report.get("ssh_compress")
                        and (ms + 1)*report["mbps"]*1000 < 8*count):
                    raise ValueError("invalid terminal sample")
        if row["mode"] == "cells":
            for item in row["tools"].values():
                if item["first"]["blocks"] < 10 or item["first"]["rows"] < 2:
                    raise ValueError("missing portable frame")
            continue
        shapes = {k: v["first"] for k, v in row["tools"].items()}
        for k, shape in shapes.items():
            if (shape["encoding"] not in ("raw", "zlib", "PNG")
                    or not 0 < shape["width"] <= 960 or not 0 < shape["height"] <= 640
                    or shape["wire_bytes"] <= 0 or len(shape["rgba_sha256"]) != 64
                    or k in ("current", "before") and shape["encoding"] != "raw"):
                raise ValueError("invalid graphics frame")
        for k in ("current", "before"):
            if k in shapes and shapes[k]["rgba_sha256"] != shapes[k+"-zlib"]["rgba_sha256"]:
                raise ValueError("compressed and plain pixels differ")
        actual = shapes["current-zlib"]["rgba_sha256"]
        if key[0] in SVG and (row.get("checked_view") != actual or not row.get("before_notes")
                              or row.get("before_view") != shapes["before-zlib"]["rgba_sha256"]):
            raise ValueError("missing SVG render check")
        if key[0] in PHOTOS and actual != shapes["before-zlib"]["rgba_sha256"]:
            raise ValueError("raster image changed")
    if seen != {(name, mode) for name in report["inputs"] for mode in modes}:
        raise ValueError("missing terminal workload")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument("--baseline", default=BASE, help="revision used to build the earlier release")
    cli.add_argument("--before", type=Path, required=True, help="release editor built from --baseline")
    cli.add_argument("--before-svgcheck", type=Path, required=True, help="same viewport adapter linked to the baseline")
    cli.add_argument("--current", type=Path, default=ROOT/"cmedit")
    cli.add_argument("--svgcheck", type=Path, default=ROOT/"target/release/examples/svgcheck")
    cli.add_argument("--runs", type=int, default=12)
    cli.add_argument("--mbps", type=float, default=0., help="pace PTY reads at 2–100 Mbit/s")
    cli.add_argument("--ssh-rtt-ms", type=float, help="use an isolated OpenSSH pipe, shaping encrypted bytes")
    cli.add_argument("--ssh-compress", action="store_true", help="also enable compression on the SSH stream")
    cli.add_argument("--only", choices=CASES, nargs="+", default=CASES)
    cli.add_argument("--photo", type=Path, default=PHOTO if PHOTO.is_file() else ROOT/"assets/workshop.png")
    args = cli.parse_args()
    if args.runs < 2 or args.mbps and not 2 <= args.mbps <= 100:
        cli.error("need two rounds or more and a rate in the suggested range")
    if args.ssh_rtt_ms is not None and (not args.mbps or not 0 <= args.ssh_rtt_ms <= 200):
        cli.error("OpenSSH requires --mbps and a round trip between 0 and 200 ms")
    if args.ssh_compress and args.ssh_rtt_ms is None:
        cli.error("--ssh-compress requires --ssh-rtt-ms")
    bins = dict(before=args.before.resolve(), current=args.current.resolve(),
                chafa=Path(shutil.which("chafa")), timg=Path(shutil.which("timg")))
    out = host()
    with tempfile.TemporaryDirectory(prefix="pt-") as tmp:
        root = Path(tmp)
        folder = root/"documents"
        folder.mkdir()
        launcher = root/"measure"
        subprocess.run(["cc", "-O2", "-DFORMAT_TIMINGS", ROOT/"tools/decoder_rss.c", "-o", launcher], check=True)
        env = environment(root)
        os.environ.clear()
        os.environ.update(env)
        docs = generate(folder, [k for k in args.only if k in SVG])
        if any(k in PHOTOS for k in args.only):
            rasters(folder, args.photo, False)
            docs.update({k:folder/k for k in args.only if k in PHOTOS})
        out.update(runs=args.runs, warmups=1, mbps=args.mbps, columns=COLUMNS, baseline=args.baseline,
                   source=source_hash(ROOT), inputs={k:digest(p) for k,p in docs.items()},
                   binaries={k:digest(v) for k,v in bins.items()}, svgcheck=digest(args.svgcheck),
                   before_svgcheck=digest(args.before_svgcheck),
                   versions={k:version([v,"--version"]) for k,v in bins.items()},
                   scripts={p.name:digest(p) for p in (Path(__file__), HERE/"fixtures.py", HERE/"render.py",
                            ROOT/"examples/svgcheck.rs", ROOT/"tools/pty_session.py", ROOT/"tools/decoder_rss.c",
                            ROOT/"tools/format_bench.py", ROOT/"tools/format_fixtures.py", ROOT/"tools/image_open.py")},
                   rows=[], flags={})
        link = None
        if args.ssh_rtt_ms is not None:
            link = ssh_link.Link(root/"ssh", args.mbps, args.ssh_rtt_ms, args.ssh_compress)
            out.update(ssh_rtt_ms=args.ssh_rtt_ms, ssh_compress=args.ssh_compress)
            out["scripts"]["ssh_link.py"] = digest(HERE/"ssh_link.py")
            for k, exe in (("ssh", "ssh"), ("sshd", ssh_link.SSHD), ("bwrap", "bwrap")):
                out["versions"][k] = version([exe, "--version" if k == "bwrap" else "-V"])
                out["binaries"][k] = digest(Path(shutil.which(exe)))
        for mode in (["paced"] if args.mbps else ["kitty", "cells"]):
            items = commands(bins, mode, len(out["cpus"]))
            out["flags"][mode] = {k:dict(args=flags, reply=reply) for k,_,flags,reply,_ in items}
            for index,key in enumerate(args.only):
                row = dict(id=key, mode=mode, file=docs[key].name, sha256=out["inputs"][key], tools={})
                pictures = exercise(row, docs[key], items, launcher, args.runs, index, args.mbps, link)
                compare(row, pictures, docs[key], args.svgcheck.resolve(), args.before_svgcheck.resolve())
                out["rows"].append(row)
                print(mode, key, *(f"{k} {v['median']['display_ms']:.2f}" for k,v in row["tools"].items()),
                      flush=True)
        if link:
            out["negotiated"] = link.negotiated
    check(out)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(out, indent=2)+"\n", encoding="utf-8")


if __name__ == "__main__":
    main()
