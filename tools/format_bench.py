#!/usr/bin/env python3
"""Linux whole-process comparisons on generated files. See docs/benchmarks/formats/."""
import argparse
from dataclasses import dataclass
import datetime
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import statistics
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BASE = "b5f9d45f00e0769d8bc342dc9469f5258e8991f8"
PHOTO = ROOT / "Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg"
EDITOR = ("before", "current")


@dataclass(frozen=True)
class Case:
    key: str
    label: str
    category: str
    file: str
    op: str
    peers: tuple
    sheet: int | None = None


def cases():
    """Each peer writes the complete answer to stdout. @ is the input file."""
    magick = "magick @ -alpha on -depth 8 rgba:-"
    for key, name, label, other in [
        ("jpeg", "photo-420.jpg", "JPEG 4:2:0", "djpeg -pnm @"),
        ("progressive", "photo-prog.jpg", "Progressive JPEG", "djpeg -pnm @"),
        ("png", "photo.png", "PNG · painting", "pngtopnm @"),
        ("png-large", "large.png", "PNG · 10.5 MP", "pngtopnm @"),
        ("png-ui", "screen.png", "PNG · transparent UI", None),
        ("png-noise", "noise.png", "PNG · noise", "pngtopnm @"),
        ("webp", "photo-lossy.webp", "WebP · lossy", "dwebp @ -quiet -mt -pam -o -"),
        ("webp-alpha", "screen-alpha.webp", "WebP · lossy with alpha", "dwebp @ -quiet -mt -pam -o -"),
        ("webp-photo-alpha", "alpha.webp", "WebP · transparent painting", "dwebp @ -quiet -mt -pam -o -"),
        ("webp-ll", "photo-lossless.webp", "WebP · lossless", "dwebp @ -quiet -mt -pam -o -"),
        ("webp-ui", "screen-lossless.webp", "WebP · lossless UI", "dwebp @ -quiet -mt -pam -o -"),
        ("gif", "photo.gif", "GIF · still", None),
        ("bmp", "large.bmp", "BMP · 24-bit", "bmptopnm @"),
        ("bmp-indexed", "indexed.bmp", "BMP · 256 colours", "bmptopnm @"),
        ("pbm", "large.pbm", "PBM · bitmap", None),
        ("pgm", "large.pgm", "PGM · grayscale", None),
        ("ppm", "large.ppm", "PPM · RGB", None),
    ]:
        yield Case(key, label, "Decode", name, "rgba", (magick, other) if other else (magick,))
    yield Case("jpeg-large", "JPEG · full 10.5 MP", "Decode", "large.jpg", "full",
               (magick, "djpeg -pnm @"))
    yield Case("jpeg-preview", "JPEG · half-size preview", "Decode", "large.jpg", "rgba",
               ("magick -define jpeg:size=2048x1280 @ -alpha on -depth 8 rgba:-",
                "djpeg -pnm -scale 1/2 @"))
    yield Case("animation", "GIF · 24 frames", "Decode", "anim.gif", "frames",
               ("magick @ -coalesce -alpha on -depth 8 rgba:-",
                "ffmpeg -loglevel error -i @ -fps_mode passthrough -pix_fmt rgba -f rawvideo -"))
    for key, label, name in [
        ("jxl", "JPEG XL · lossy", "photo-1.jxl"),
        ("jxl-ll", "JPEG XL · lossless", "photo-0.jxl"),
        ("jxl-ui", "JPEG XL · lossless UI", "screen-0.jxl"),
        ("jxl-tiles", "JPEG XL · large lossless", "tiles-0.jxl"),
        ("jxl-large", "JPEG XL · large lossy", "tiles-1.jxl"),
    ]:
        yield Case(key, label, "Decode", name, "rgba",
                   ("djxl @ - --output_format=pam --bits_per_sample=8 --num_threads=NCPU --quiet",))

    def png_peers(depth=24):
        # Hold pixel format and metadata policy constant while varying
        # compression. ImageMagick's default may produce a smaller file.
        base = "magick @ -strip -depth 8"
        return (f"{base} -define png:compression-level=1 PNG{depth}:-", f"{base} PNG{depth}:-")

    for src, label in [("photo", "painting"), ("screen", "UI"), ("large", "large painting")]:
        yield Case("png-" + src + "-out", "PNG · " + label, "Export", src + ".bmp", "png",
                   png_peers())
        yield Case("jpeg-" + src + "-out", "JPEG · " + label, "Export", src + ".bmp", "jpeg",
                   ("magick @ -strip -sampling-factor 4:4:4 -quality 90 jpeg:-",
                    "cjpeg -quality 90 -sample 1x1 @"))
    yield Case("png-alpha-out", "PNG · WebP with alpha", "Export", "alpha.webp", "png", png_peers(32))
    for stem, label in [("large", "large PPM"), ("noise", "noise PPM")]:
        yield Case("png-" + stem + "-ppm", "PNG · " + label, "Export", stem + ".ppm", "png",
                   png_peers() + ("pnmtopng -compression 1 @",))
    for key, label in [("chart", "SVG · chart"), ("curves", "SVG · curves")]:
        yield Case(key, label, "Render", key + ".svg", "svg", ("resvg @ -c", "rsvg-convert @"))
    yield Case("svgz", "SVGZ · chart", "Render", "chart.svgz", "svg", ("resvg @ -c", "rsvg-convert @"))
    yield Case("pdf-chart", "PDF · chart at 144 dpi", "Render", "chart.pdf", "pdf",
               ("pdftoppm -f 1 -singlefile -r 144 -png @", "pdftocairo -f 1 -singlefile -r 144 -png @ -"))

    yield Case("utf8", "Plain UTF-8 · 8 MiB", "Read text", "log.txt", "convert",
               ("iconv -f UTF-8 -t UTF-8 @",))
    yield Case("short-lines", "Text · 3.1M short lines", "Read text", "readings.txt", "convert",
               ("iconv -f UTF-8 -t UTF-8 @",))
    for ext, special in [("rtf", "unrtf --text @"), ("docx", "docx2txt @ -"),
                         ("odt", "odt2txt --width=-1 --encoding=UTF-8 @"), ("epub", None)]:
        tools = ("pandoc -t plain --wrap=none @",)
        if special:
            tools += (special, "soffice -env:UserInstallation=$PROFILE_URI --headless --nologo "
                               "--norestore --nodefault --cat @")
        yield Case(ext, ext.upper(), "Read text", "log." + ext, "convert",
                   tools)
    yield Case("pdf", "PDF · 100 pages", "Read text", "log.pdf", "convert",
               ("pdftotext -raw -nopgbrk @ -",))

    gnumeric = "ssconvert --recalc -T Gnumeric_stf:stf_csv @ fd://1"
    yield Case("xlsx", "XLSX · values", "Tables", "orders.xlsx", "convert", (gnumeric, "xlsx2csv @"))
    yield Case("ods", "ODS · values", "Tables", "orders.ods", "convert", (gnumeric,))
    yield Case("formula", "XLSX · 24,000 formulas", "Tables", "totals.xlsx", "convert", (gnumeric,))
    for ext in ("xlsx", "ods"):
        yield Case(ext + "-limit", ext.upper() + " · formula limit", "Tables", "multi." + ext,
                   "convert", (), sheet=3)
    yield Case("records", "CSV · count records", "Tables", "orders.csv", "count",
               ("mlr --icsv --implicit-csv-header --onidx count @", "csvtool height @"))
    yield Case("table", "CSV · build editable table", "Tables", "orders.csv", "table", ())
    yield Case("lf", "CSV · normalize CRLF", "Tables", "orders.csv", "convert", ("dos2unix -q",))
    yield Case("list", "ZIP · list 30,000 files", "Archives", "tree.zip", "convert", ("unzip -l @",))
    unpack = ("unzip -p @", "7z x -so -bd @")
    yield Case("unpack", "ZIP · mixed members", "Archives", "payload.zip", "unpack", unpack)
    yield Case("member", "ZIP · large member", "Archives", "large-member.zip", "unpack", unpack)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def environment(home):
    env = {k: os.environ[k] for k in ("PATH", "LD_LIBRARY_PATH", "GNUMERIC_PLUGIN_PATH",
                                     "GSETTINGS_SCHEMA_DIR", "pandoc_datadir") if k in os.environ}
    for key in ("XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME",
                "XDG_RUNTIME_DIR", "TMPDIR"):
        path = home/key
        path.mkdir(mode=0o700)
        env[key] = str(path)
    cores = str(len(os.sched_getaffinity(0)))
    return dict(env, HOME=str(home), LC_ALL="C.UTF-8", TZ="UTC", GSETTINGS_BACKEND="memory",
                MAGICK_THREAD_LIMIT=cores, OMP_NUM_THREADS=cores, RAYON_NUM_THREADS=cores,
                GOMAXPROCS=cores, PYTHONDONTWRITEBYTECODE="1")


def tool_version(name, env):
    if name in ("docx2txt", "csvtool"):
        # These two tools do not implement --version. Handle both installed
        # Debian packages and copies extracted into a temporary prefix.
        prefix = Path(shutil.which(name)).resolve().parent.parent
        if prefix == Path("/usr") and shutil.which("dpkg-query"):
            result = subprocess.run(["dpkg-query", "-W", "-f=${Version}", name],
                                    env=env, capture_output=True, text=True)
            if result.returncode == 0 and result.stdout:
                return result.stdout
        for path in sorted((prefix/"share/doc"/name).glob("changelog.Debian*.gz")):
            with gzip.open(path, "rt") as stream:
                match = re.match(r"\S+ \(([^)]+)\)", stream.readline(512))
                if match:
                    return match[1]
        return None
    flags = {"magick": "-version", "ffmpeg": "-version", "cjpeg": "-version", "djpeg": "-version",
             "dwebp": "-version", "unzip": "-v", "pdftocairo": "-v", "pdftoppm": "-v",
             "pdftotext": "-v", "pngtopnm": "-version", "bmptopnm": "-version",
             "pnmtopng": "-version", "7z": "-h"}
    result = subprocess.run([name, flags.get(name, "--version")], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=20)
    lines = result.stdout.strip().splitlines()
    if name == "soffice":
        return next(line for line in lines if line.startswith("LibreOffice"))
    return lines[0]


def commands(case, builds, strict):
    commands = {}
    for label, release in builds.items():
        if case.op == "convert":
            options = ["--sheet", str(case.sheet)] if case.sheet else []
            commands[label] = [release/"cmedit", "--convert", *options, case.file]
        else:
            commands[label] = [release/"examples/format_io", case.op, case.file]
    for cmd in case.peers:
        args = shlex.split(cmd.replace("NCPU", str(len(os.sched_getaffinity(0)))).replace("@", case.file))
        name = args[0]
        if not shutil.which(name):
            if strict:
                raise FileNotFoundError(name)
            print(f"Skipping missing tool {name}", file=sys.stderr)
            continue
        if name == "unrtf" and "UNRTF_PATH" in os.environ:
            args[1:1] = ["-P", os.environ["UNRTF_PATH"]]
        if name == "magick" and case.op == "png" and "-define" not in args:
            name = "magick-default"
        if name in commands:
            raise ValueError(f"duplicate command for {name} on {case.key}")
        commands[name] = args
    return commands


def invoke(case, name, command, folder, helper, check):
    from format_outputs import validate

    with tempfile.TemporaryDirectory(dir=folder.parent) as home:
        env = environment(Path(home))
        result = Path(home)/"answer"
        cmd = command
        if name == "soffice":
            profile = (Path(home)/"profile").as_uri()
            cmd = [arg.replace("$PROFILE_URI", profile) for arg in command]
        if helper:
            cmd = [helper, *cmd]
        source = folder/case.file if name == "dos2unix" else Path(os.devnull)
        with source.open("rb") as inp, result.open("wb") as out:
            proc = subprocess.run(cmd, cwd=folder, env=env, stdin=inp, stdout=out,
                                  stderr=subprocess.PIPE, timeout=120)
        if proc.returncode != 0:
            raise RuntimeError(f"{case.key} {name} exited {proc.returncode}: {proc.stderr[-500:]!r}")
        sha = digest(result)
        if check is None:
            summary = validate(case, folder, name, result, proc.stderr, env)
            if (case.op == "png" or case.key == "curves") and name in EDITOR:
                shutil.copyfile(result, folder/f"{case.key}-{name}.png")
            # Persist portable commands, with the build directory labelled separately.
            command = list(command)
            if name in EDITOR:
                command[0] = command[0].name
            if name == "unrtf" and "-P" in command:
                command[2] = "$UNRTF_PATH"
            return dict(command=command, stdin=case.file if name == "dos2unix" else None,
                        bytes=result.stat().st_size, sha256=sha, validation=summary, samples=[])
        if check["sha256"] != sha:
            raise ValueError(f"{case.key} {name} output changed during benchmark")
        match = re.search(rb"wall_ns=(\d+) cpu_us=(\d+) peak_rss_kib=(\d+)\s*$", proc.stderr)
        if not match:
            raise ValueError(f"missing benchmark counters for {case.key} {name}")
        return [int(x) for x in match.groups()]


def summarize(samples):
    elapsed, cpu, rss = zip(*samples)
    median = statistics.median
    q1, _, q3 = statistics.quantiles(elapsed, n=4, method="inclusive")
    return dict(wall_ms=round(median(elapsed)/1e6, 4), cpu_ms=round(median(cpu)/1e3, 4),
                peak_mib=round(median(rss)/1024, 4), q1_ms=round(q1/1e6, 4), q3_ms=round(q3/1e6, 4))


def output_hash(result):
    # Two different lossless encodings can describe the same page.
    return result["validation"].get("rgba_sha256", result["sha256"])


def validate_outputs(key, op, outputs, folder=None):
    old, new = (output_hash(outputs[k]) for k in EDITOR)
    if old == new:
        return
    if (key, op) != ("curves", "svg"):
        raise ValueError(f"{key} changed output")
    import raster_compare
    from PIL import Image
    current = outputs["current"]["validation"]
    if folder is not None:
        with Image.open(folder/"curves-before.png") as a, Image.open(folder/"curves-current.png") as b:
            current["antialias"] = raster_compare.compare(a.convert("RGBA"), b.convert("RGBA"))
    # Both builds also passed the independent resvg comparison in
    # format_outputs.image_check. Recheck its bound on saved results.
    for name in EDITOR:
        proof = outputs[name]["validation"]
        if (proof["width"], proof["height"]) != (1440, 1120) or not 0 <= proof["mean_error"] <= 5:
            raise ValueError(f"{key} failed independent render comparison")
    raster_compare.check(current.get("antialias"), (1440, 1120), old, new, scaled=False)


def trials(case, cmds, folder, helper, runs, index):
    outputs = {}
    for name, command in cmds.items():
        try:
            outputs[name] = invoke(case, name, command, folder, None, None)
        except Exception as e:
            raise RuntimeError(f"{case.key}, {name}: {e}") from e
    validate_outputs(case.key, case.op, outputs, folder)
    if helper:
        for i in range(runs):
            names = list(cmds)
            first = (index+i) % len(names)
            for name in names[first:]+names[:first]:
                entry = outputs[name]
                entry["samples"].append(invoke(case, name, cmds[name], folder, helper, entry))
        for entry in outputs.values():
            entry["median"] = summarize(entry["samples"])
    return outputs


def measure(case, folder, helper, builds, runs, strict, index):
    cmds = commands(case, builds, strict)
    source = folder/case.file
    outputs = trials(case, cmds, folder, helper, runs, index)
    row = dict(id=case.key, label=case.label, category=case.category, op=case.op, file=case.file,
               bytes=source.stat().st_size, sha256=digest(source), tools=outputs)
    if case.op == "png":
        # Keep the reader fixed. Only the writer of the input file changes.
        reader = builds["current"]/"examples/format_io"
        cmds = {label: [reader, "rgba", f"{case.key}-{label}.png"] for label in EDITOR}
        reopen = Case(case.key, case.label, "Decode", case.file, "rgba", ())
        row["reopen"] = trials(reopen, cmds, folder, helper, runs, index)
    return row


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def compile_release(root, retention=False):
    release = root/"target/release"
    more = ["--example", "format_memory"] if retention else []
    subprocess.run(["cargo", "build", "--offline", "--release", "--bin", "cmedit",
                    "--example", "format_io", *more, "--target-dir", root/"target"], check=True, cwd=root)
    return release


def build_pair(directory, revision, retention=False):
    saved = directory/"before"
    archive = directory/"source.tar"
    git("archive", "--format=tar", f"--output={archive}", revision)
    with tarfile.open(archive) as tar:
        tar.extractall(saved, filter="data")
    archive.unlink()
    shutil.copyfile(ROOT/"examples/format_io.rs", saved/"examples/format_io.rs")
    if retention:
        for name in ("examples/format_memory.rs", "tests/original/allocation.rs"):
            shutil.copyfile(ROOT/name, saved/name)
    return {"before": compile_release(saved, retention), "current": compile_release(ROOT, retention)}


def document_memory(folder, builds, chosen):
    # Reuse the exact same files. Count one open document per input, even
    # when the command benchmarks use it for several different operations.
    probes = {k: path/"examples/format_memory" for k, path in builds.items()}
    files = {}
    for name in sorted({case.file for case in chosen}):
        row = {}
        for build, exe in probes.items():
            with tempfile.TemporaryDirectory(dir=folder.parent) as home:
                output = subprocess.check_output([exe, name], cwd=folder, env=environment(Path(home)),
                                                 stdin=subprocess.DEVNULL, text=True, timeout=120)
            row[build] = []
            for line in output.splitlines():
                allocated, live, closed, shape = json.loads(line)
                if row.setdefault("shape", shape) != shape:
                    raise ValueError(f"document changed in memory probe for {name}")
                row[build].append([allocated, live, closed])
        files[name] = row
    return dict(source_sha256=digest(ROOT/"examples/format_memory.rs"),
                counter_sha256=digest(ROOT/"tests/original/allocation.rs"),
                binaries={k: digest(p) for k, p in probes.items()}, warmups=1, runs=3,
                shape=["buffer_bytes", "lines", "sections", "table_rows", "table_cols", "width", "height"],
                sample_columns=["requested_bytes", "open_bytes", "after_close_bytes"], files=files)


def source_hash(root):
    files = [root/f for f in ("build.rs", "Cargo.toml", "Cargo.lock", "docs/manual.md", "examples/format_io.rs")]
    for name in ("src", "assets"):
        files.extend(p for p in (root/name).rglob("*") if p.is_file())
    h = hashlib.sha256()
    for path in sorted(files):
        h.update(str(path.relative_to(root)).encode() + b"\0" + bytes.fromhex(digest(path)))
    return h.hexdigest()


def terminal_trials(directory, builds, revision, runs, dest, editors):
    """Reuse the editor's end-to-end PTY drivers with the same two release executables."""
    subprocess.run(["make"], check=True, cwd=ROOT)
    dest.mkdir(parents=True, exist_ok=True)
    checkout = git("rev-parse", "HEAD")
    sources = {k: source_hash(path.parent.parent) for k, path in builds.items()}
    suites = [
        ("table", "table_bench", []), ("wide", "table_bench", ["--wide"]),
        ("text", "compare", ["--keys", "32", "--short-lines"]), ("readers", "reader_bench", []),
        ("pages", "page_bench", []),
    ]
    if editors:
        suites.append(("editors", "format_editors", []))
    for key, script, more in suites:
        result = directory/f"pty-{key}.json"
        # The PTY drivers create private homes below TMPDIR. Keep the
        # nested editor control sockets within the Unix path limit.
        with tempfile.TemporaryDirectory(prefix="cm-") as home:
            env = environment(Path(home))
            env["TMPDIR"] = home
            if "REFERENCE" in os.environ:
                env["REFERENCE"] = str(Path(os.environ["REFERENCE"]).resolve())
            if key == "editors" and "VIMRUNTIME" in os.environ:
                env["VIMRUNTIME"] = os.environ["VIMRUNTIME"]
            subprocess.run([sys.executable, "-B", ROOT/f"tools/{script}.py", "--previous",
                            builds["before"]/"cmedit", "--runs", str(runs), "--output", result, *more],
                           cwd=ROOT, env=env, check=True)
        report = json.loads(result.read_text())
        scripts = {"format_bench.py", "format_fixtures.py", "pty_session.py", "compare.py", f"{script}.py"}
        report.update(cpus=sorted(os.sched_getaffinity(0)), checkout=checkout,
                      scripts={f: digest(ROOT/"tools"/f) for f in sorted(scripts)})
        for build, label in zip(EDITOR, ["Previous", "Rust"]):
            binary = report["binaries"][label]
            if binary["binary_sha256"] != digest(builds[build]/"cmedit"):
                raise ValueError(f"{key} used an unexpected {label} executable")
            binary.update(source_sha256=sources[build], commit=revision if build == "before" else None)
        (dest/result.name).write_text(json.dumps(report, indent=2)+"\n")


def metadata(directory, builds, revision, source, programs, runs):
    import PIL
    import zlib
    from PIL import features

    with tempfile.TemporaryDirectory(dir=directory) as home:
        env = environment(Path(home))
        tools = {p: {"version": tool_version(p, env), "sha256": digest(Path(shutil.which(p)))}
                 for p in sorted(programs)}
    binaries = {k: {"cmedit_sha256": digest(path/"cmedit"),
                    "adapter_sha256": digest(path/"examples/format_io"),
                    "source_sha256": source_hash(path.parent.parent)}
                for k, path in builds.items()}
    model = next((s.split(":", 1)[1].strip() for s in Path("/proc/cpuinfo").read_text().splitlines()
                  if s.startswith("model name")), platform.machine())
    return dict(schema=1, utc=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
                platform=platform.platform(), cpu=model, cpus=sorted(os.sched_getaffinity(0)),
                python=platform.python_version(), pillow=PIL.__version__, zlib=zlib.ZLIB_RUNTIME_VERSION,
                libjpeg_turbo=features.version_feature("libjpeg_turbo"), webp=features.version("webp"),
                rustc=subprocess.check_output(["rustc", "--version"], text=True).strip(),
                baseline=revision, checkout=git("rev-parse", "HEAD"),
                modified=bool(git("status", "--porcelain", "--", "src", "assets", "Cargo.*",
                                  "build.rs", "docs/manual.md")),
                builds=binaries, tools=tools, photo=source.name, photo_sha256=digest(source),
                adapter_source_sha256=digest(ROOT/"examples/format_io.rs"),
                scripts={p: digest(ROOT/"tools"/p) for p in ("decoder_rss.c", "format_bench.py",
                                                               "format_fixtures.py", "format_outputs.py", "raster_compare.py")},
                filesystem=subprocess.check_output(["stat", "-f", "-c", "%T", directory], text=True).strip(),
                runs=runs, warmups=1, sample_columns=["wall_ns", "cpu_us", "peak_rss_kib"],
                order="Rotate listed commands by (workload index + round index) modulo count",
                workloads=[])


def check_memory(report):
    heap = report["retention"]
    if len(report["cpus"]) != 1 or set(heap["files"]) != {r["file"] for r in report["workloads"]}:
        raise ValueError("mismatched allocation inputs")
    for name, row in heap["files"].items():
        for build in EDITOR:
            if (len(row["shape"]) != len(heap["shape"]) or len(row[build]) != heap["runs"]
                    or any(not (0 < live <= total and closed == 0) for total, live, closed in row[build])):
                raise ValueError(f"unexpected heap counts after opening and closing {name} in {build}")


def check(report):
    if report["schema"] != 1 or not report["workloads"] or report["runs"] < 2:
        raise ValueError("missing release measurements")
    if "retention" in report:
        check_memory(report)
    keys = set()
    for row in report["workloads"]:
        if row["id"] in keys:
            raise ValueError(f"duplicate {row['id']}")
        keys.add(row["id"])
        for group in (["tools", "reopen"] if row["op"] == "png" else ["tools"]):
            results = row[group]
            validate_outputs(row["id"], row["op"], results)
            for name, entry in results.items():
                data = entry["samples"]
                if len(data) != report["runs"] or not all(len(s) == 3 and min(s) > 0 for s in data):
                    raise ValueError(f"invalid samples for {row['id']} {name}")
                if entry["median"] != summarize(data) or len(entry["sha256"]) != 64:
                    raise ValueError(f"invalid summary for {row['id']} {name}")
                if name not in EDITOR and entry["command"][0] not in report["tools"]:
                    raise ValueError(f"unknown program {name}")
                if group == "reopen" and entry["sha256"] != output_hash(row["tools"][name]):
                    raise ValueError(f"PNG failed to round trip in {row['id']}")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--baseline", default=BASE, help="Git commit to build with the same adapter")
    cli.add_argument("--runs", type=int, default=9)
    cli.add_argument("--cpus", help="comma-separated logical CPU IDs for the trials, e.g. 2,3,4,5")
    cli.add_argument("--output", type=Path, default=ROOT/"target/format-bench.json")
    cli.add_argument("--photo", type=Path, default=PHOTO if PHOTO.is_file() else ROOT/"assets/workshop.png")
    cli.add_argument("--only", nargs="+", choices=[c.key for c in cases()])
    cli.add_argument("--strict", action="store_true", help="require every competing program")
    cli.add_argument("--preflight", action="store_true", help="only validate outputs, with no timings")
    cli.add_argument("--retention", action="store_true",
                     help="also count open and released document allocations on a single CPU")
    cli.add_argument("--pty-dir", type=Path, help="run paired interactive editor trials only, saving JSON here")
    cli.add_argument("--editors", action="store_true", help="also test Vim and GNU nano in --pty-dir")
    cli.add_argument("--check", type=Path, help="check recorded samples and medians, without rebuilding")
    args = cli.parse_args()
    if args.check:
        check(json.loads(args.check.read_text()))
        print(f"{args.check} passed")
        return
    if args.runs < 2 or not sys.platform.startswith("linux"):
        cli.error("measure on Linux with at least two runs")
    if args.pty_dir and (args.preflight or args.only or args.retention):
        cli.error("--pty-dir uses the full interactive suite")
    if args.editors and not args.pty_dir:
        cli.error("--editors needs --pty-dir")
    if args.cpus:
        try:
            affinity = set(map(int, args.cpus.split(",")))
        except ValueError:
            cli.error("expected comma-separated CPU IDs")
        if not affinity.issubset(os.sched_getaffinity(0)):
            cli.error("some requested CPUs are unavailable")
    if args.retention and len(affinity if args.cpus else os.sched_getaffinity(0)) != 1:
        cli.error("--retention needs a single CPU, for example --cpus 2")
    chosen = [c for c in cases() if not args.only or c.key in args.only]
    for tool, group in [("cjxl", "jxl"), ("djxl", "jxl"), ("resvg", "curves")]:
        if not args.pty_dir and not shutil.which(tool) and any(c.key.startswith(group) for c in chosen):
            if args.strict:
                cli.error(f"missing {tool}")
            print(f"Skipping {group} without {tool}", file=sys.stderr)
            chosen = [c for c in chosen if not c.key.startswith(group)]
    if not chosen:
        cli.error("no available workloads")
    revision = git("rev-parse", "--verify", "--end-of-options", args.baseline+"^{commit}")
    from format_fixtures import documents, rasters
    with tempfile.TemporaryDirectory(prefix="cmedit-formats-") as tmp:
        directory = Path(tmp).resolve()
        builds = build_pair(directory, revision, args.retention)
        if args.cpus:
            os.sched_setaffinity(0, affinity)
        if args.pty_dir:
            terminal_trials(directory, builds, revision, args.runs, args.pty_dir, args.editors)
            return
        folder = directory/"input"
        folder.mkdir()
        helper = None
        if not args.preflight:
            helper = directory/"measure"
            subprocess.run([os.environ.get("CC", "cc"), "-O2", "-DFORMAT_TIMINGS",
                            ROOT/"tools/decoder_rss.c", "-o", helper], check=True)
        jxl = any(c.file.endswith(".jxl") for c in chosen)
        if any(c.category in ("Decode", "Export") for c in chosen):
            rasters(folder, args.photo, jxl)
        if any(c.category not in ("Decode", "Export") for c in chosen):
            documents(folder)
        programs = {cmd[0] for c in chosen for name, cmd in commands(c, builds, args.strict).items()
                    if name not in EDITOR}
        if jxl:
            programs.add("cjxl")
        report = metadata(directory, builds, revision, args.photo, programs, args.runs)
        for i, case in enumerate(chosen):
            row = measure(case, folder, helper, builds, args.runs, args.strict, i)
            report["workloads"].append(row)
            if args.preflight:
                print(case.key, "validated", ", ".join(row["tools"]), flush=True)
            else:
                print(case.key, " ".join(f"{name} {m['median']['wall_ms']:.2f}ms"
                                         for name, m in row["tools"].items()), flush=True)
        if args.retention:
            report["retention"] = document_memory(folder, builds, chosen)
            check_memory(report)
            print("Checked retained heap for", len(report["retention"]["files"]), "documents", flush=True)
        if not args.preflight:
            check(report)
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False)+"\n")
            print(f"Wrote {args.output}")


if __name__ == "__main__":
    main()
