"""Time identical, verified paragraphs in four reading views under Linux PTYs.

The terminal ignores probes. Reconstruct each synchronized frame and check
the top paragraph or line count before timing the next operation. Check
the unwrapped output of each executable separately from the timed steps.
"""
import argparse
import fcntl
import hashlib
import io
import json
from pathlib import Path
import platform
import statistics
import struct
import subprocess
import tempfile
import termios
import time
import zipfile

import pty_session as pty
from compare import BINS, describe, measure_key, percentile, rss, until_frame


def archive(parts):
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as z:
        for name, text in parts.items():
            z.writestr(zipfile.ZipInfo(name), text.encode(), compress_type=zipfile.ZIP_DEFLATED)
    return data.getvalue()


def fixtures(n):
    lines = [f"Para {i:06} " + "A clear morning with the sound of the sea outside the window. " +
             "The last boat leaves at dusk." for i in range(n)]
    assert 80 < len(lines[0]) < 119
    plain = "".join(line + "\n\n" for line in lines).encode()
    yield "book.rtf", (r"{\rtf1\ansi " + "".join(r"\b " + s[:11] + r"\b0 " +
                       s[11:] + r"\par " for s in lines) + "}").encode(), \
        "".join(line + "\n" for line in lines).encode()
    yield "book.docx", archive({
        "word/document.xml": "<w:document><w:body>" + "".join(
            "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>" + s[:11] + "</w:t></w:r>"
            "<w:r><w:t>" + s[11:] + "</w:t></w:r></w:p>" for s in lines) +
            "</w:body></w:document>"}), plain
    yield "book.odt", archive({
        "mimetype": "application/vnd.oasis.opendocument.text",
        "META-INF/manifest.xml": "<manifest/>",
        "content.xml": '<office:document-content><office:automatic-styles>'
            '<style:style style:name="b"><style:text-properties fo:font-weight="bold"/>'
            '</style:style></office:automatic-styles><office:body><office:text>' +
            "".join('<text:p><text:span text:style-name="b">' + s[:11] +
                    "</text:span>" + s[11:] + "</text:p>" for s in lines) +
            "</office:text></office:body></office:document-content>"}), plain
    chapters = range(0, n, 120)
    yield "book.epub", archive({
        "mimetype": "application/epub+zip",
        "META-INF/container.xml": '<container><rootfiles><rootfile full-path="book.opf"/>'
            '</rootfiles></container>',
        "book.opf": '<package><manifest>' + "".join(
            f'<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>'
            for i in chapters) + '</manifest><spine>' +
            "".join(f'<itemref idref="c{i}"/>' for i in chapters) + '</spine></package>',
        **{f"c{i}.xhtml": "<html><body>" + "".join(
            "<p><b>" + s[:11] + "</b>" + s[11:] + "</p>" for s in lines[i:i+120]) +
            "</body></html>" for i in chapters}}), plain


def sample(exe, name, data, expected, n, pages, check):
    pty.BINARY = str(exe)
    stride = 1 if name.endswith(".rtf") else 2
    with tempfile.TemporaryDirectory(prefix="reader-") as home:
        path = Path(home) / name
        path.write_bytes(data)
        if check:
            result = subprocess.run([exe, path], cwd=home, env={"HOME": home, "LANG": "C.UTF-8"},
                                    capture_output=True, timeout=30, check=True)
            if result.stdout != expected:
                raise AssertionError((name, exe, result.stdout[:150], expected[:150], result.stderr[:200]))
        start = time.perf_counter_ns()
        s = pty.Session(home, [name], rows=40, cols=120)
        try:
            opens = until_frame(s, start, lambda screen: screen.has("Para 000000") and
                                screen.has(f"Ln 1 of {stride*n}"))
            memory = rss(s)["VmRSS"]
            times = []
            for i in range(pages):
                line = (i+1)*37
                times.append(measure_key(s, b"\x1b[6~", lambda screen:
                    screen.has(f"Ln {line+1} of") and
                    screen.has(f"Para {(line+stride-1)//stride:06}")))
            measure_key(s, b"\x1b[F", lambda screen: screen.has(f"Para {n-1:06}"))
            measure_key(s, b"\x1b[H", lambda screen: screen.has("Para 000000"))
            s.screen = pty.Screen(40, 80)
            start = time.perf_counter_ns()
            fcntl.ioctl(s.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 80, 640, 640))
            resize = until_frame(s, start, lambda screen: screen.has("Para 000000") and
                                 screen.has(f"Ln 1 of {(stride+1)*n}"))
            peak = rss(s)["VmHWM"]
            s.send(b"\x11")
            assert s.wait_exit(6) and s.status == 0 and path.read_bytes() == data
            return {"open_ms": opens, "open_mib": memory, "page_p50_ms": statistics.median(times),
                    "page_p95_ms": percentile(times, .95), "resize_ms": resize, "peak_mib": peak}
        finally:
            s.close()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--runs", type=int, default=5)
    p.add_argument("--paragraphs", type=int, default=6000)
    p.add_argument("--pages", type=int, default=30)
    p.add_argument("--output", type=Path, default=Path("target/readers.json"))
    p.add_argument("--previous", type=Path)
    args = p.parse_args()
    assert 0 < args.pages and args.pages*37+40 < args.paragraphs <= 14000 and args.runs > 0
    bins = BINS if args.previous is None else {"Previous": args.previous.resolve(), "Rust": BINS["Rust"]}
    results = dict(platform=platform.platform(), runs=args.runs, paragraphs=args.paragraphs, page_keys=args.pages, workloads={},
                   binaries={k: describe(v, archived=k=="Previous") for k, v in bins.items()})
    for name, data, expected in fixtures(args.paragraphs):
        records = {k: [] for k in bins}
        for i in range(args.runs):
            for key in list(bins)[::1 if i % 2 == 0 else -1]:
                records[key].append(sample(bins[key], name, data, expected, args.paragraphs,
                                           args.pages, i == 0))
        medians = {k: {metric: round(statistics.median(r[metric] for r in rows), 4)
                       for metric in rows[0]} for k, rows in records.items()}
        print(name, medians, flush=True)
        results["workloads"][name] = dict(samples=records, medians=medians, bytes=len(data),
                                          exported_sha256=hashlib.sha256(expected).hexdigest(),
                                          fixture_sha256=hashlib.sha256(data).hexdigest())
        args.output.write_text(json.dumps(results, indent=2)+"\n")


if __name__ == "__main__":
    main()
