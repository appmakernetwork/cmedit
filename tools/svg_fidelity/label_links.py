#!/usr/bin/env python3
"""Compare uncapped complete label frames from both builds on the same OpenSSH link."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"picture_bench"))
from fixtures import HERE, ROOT
from format_bench import digest, environment, source_hash
import labels
import limited_ssh
from render import host
import ssh_link
import terminal


def check(report, controls):
    if (any(report[k] != controls[k] for k in ("editors", "fonts", "source", "cpus", "links",
                                               "mbps", "rtt_ms", "ssh", "columns"))
            or report["runs"] != 8 or report["warmups"] != 1):
        raise ValueError("different builds, fonts or network settings")
    for row, ref in zip(report["rows"], controls["rows"], strict=True):
        if (row["id"] != ref["id"] or row["input"] != ref["input"]
                or set(row["results"]) != set(limited_ssh.MODES)):
            raise ValueError("different label or missing link mode")
        for mode, tools in row["results"].items():
            if set(tools) != {"before", "current"}:
                raise ValueError("missing build")
            for name, tool in tools.items():
                shape = ref["tools"][name]["first"]
                data = tool["samples"]
                if (len(data) != report["runs"] or tool["median"] != terminal.summary(data)
                        or tool["first"] != shape or shape["rgba_sha256"] != ref["rgba"]):
                    raise ValueError("remote frame differs from the full-font control")
                for ms, peak, count, cpu, preview, through in data:
                    if (min(ms, peak, cpu) <= 0 or count < shape["wire_bytes"]
                            or (preview is None) != (through is None)
                            or preview is not None and not (0 < preview <= ms and 0 < through <= count)
                            or mode == "ssh" and 8*count > (ms+1)*report["mbps"]*1000):
                        raise ValueError("bad remote measurements")


def collect(before, current, control, root):
    labels.check(control)
    report = host()
    report.update(editors=[digest(before),digest(current)], columns=list(terminal.COLUMNS),
                  fonts={name:digest(labels.FONT_DIR/name) for name in labels.FONTS},
                  scripts={p.name:digest(p) for p in [Path(__file__), HERE/"labels.py", HERE/"terminal.py",
                           HERE/"ssh_link.py", ROOT/"tools/image_open.py", ROOT/"tools/pty_session.py",
                           ROOT/"tools/decoder_rss.c"]},
                  source=source_hash(ROOT), runs=8, warmups=1, mbps=10, rtt_ms=40, rows=[],
                  ssh={k:digest(Path(shutil.which(v))) for k,v in
                       (("ssh", "ssh"), ("sshd", ssh_link.SSHD), ("bwrap", "bwrap"))})
    launcher = root/"measure"
    subprocess.run(["cc", "-O2", "-DFORMAT_TIMINGS", ROOT/"tools/decoder_rss.c", "-o", launcher], check=True)
    env = environment(root)
    os.environ.clear()
    os.environ.update(env)
    links = {k:ssh_link.Link(root/k, report["mbps"], report["rtt_ms"], k=="ssh-c") for k in limited_ssh.MODES}
    programs = [("before",before,[],"zlib",True), ("current",current,[],"zlib",True)]
    for i,(name,text) in enumerate(labels.drawings()):
        path = root/(name+".svg")
        path.write_text(text, encoding="utf-8")
        row = dict(id=name, input=digest(path), results={})
        for mode in (reversed(limited_ssh.MODES) if i%2 else limited_ssh.MODES):
            captures = dict(id=name, tools={})
            terminal.exercise(captures,path,programs,launcher,report["runs"],i,report["mbps"],links[mode])
            row["results"][mode] = captures["tools"]
        print(name, *(f"{k} {record['before']['median']['display_ms']:.2f} to "
                      f"{record['current']['median']['display_ms']:.2f} ms"
                      for k, record in row["results"].items()), flush=True)
        report["rows"].append(row)
    report["links"] = {name:link.negotiated for name,link in links.items()}
    check(report,control)
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--before", type=Path, required=True)
    p.add_argument("--current", type=Path, required=True)
    p.add_argument("--labels", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="remote-labels-") as folder:
        ref = json.loads(args.labels.read_text(encoding="utf-8"))
        data = collect(args.before.resolve(), args.current.resolve(), ref, Path(folder))
    args.output.write_text(json.dumps(data,separators=(",", ":"))+"\n",encoding="utf-8")
