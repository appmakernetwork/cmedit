#!/usr/bin/env python3
"""Check the same SVGs on a shared CPU, over paced OpenSSH, with a hard editor limit."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from fixtures import HERE, LABELS, ROOT, generate
import budget
from format_bench import digest, environment, source_hash
from render import host
import ssh_link
import terminal

MODES = ("ssh", "ssh-c")
LIMIT = 40
RUNS = 3


def check(data, pressure, links):
    if (data["limit_mib"] != LIMIT or pressure["limit_mib"] != LIMIT
            or data["runs"] != RUNS or data["warmups"] != 1
            or data["editor"] != pressure["editor"] or data["inputs"] != pressure["inputs"]
            or data["cpus"] != pressure["cpus"] or len(data["cpus"]) != 1
            or [r["id"] for r in data["rows"]] != list(LABELS)
            or tuple(data["columns"]) != terminal.COLUMNS):
        raise ValueError("different inputs, editor, CPU or memory settings")
    for mode in MODES:
        ref = links[mode,1]
        if (data["negotiated"][mode] != ref["negotiated"] or data["mbps"] != ref["mbps"]
                or data["ssh_rtt_ms"] != ref["ssh_rtt_ms"]
                or data["binaries"] != {k:ref["binaries"][k] for k in ("ssh","sshd","bwrap")}):
            raise ValueError("different SSH settings")
    for row in data["rows"]:
        key = row["id"]
        if set(row["tools"]) != set(MODES):
            raise ValueError("incomplete link test")
        for mode, item in row["tools"].items():
            first = item["first"]
            expected = pressure["fresh"][key][0]
            if (first["rgba_sha256"] != pressure["rgba"][key]
                    or any(first[k] != expected[k] for k in ("width","height"))
                    or first["encoding"] not in ("raw","zlib") or first["wire_bytes"] <= 0):
                raise ValueError(f"different capped SSH graphic on {key}")
            trials = item["samples"]
            if len(trials) != RUNS or item["median"] != terminal.summary(trials):
                raise ValueError(f"inconsistent samples on {key}")
            for ms, peak, count, cpu, preview, through in trials:
                if (not 0 < peak <= LIMIT or min(ms,cpu) <= 0 or count < first["wire_bytes"]
                        or (preview is None) != (through is None)
                        or preview is not None and not (0 < preview <= ms and 0 < through <= count)
                        or mode == "ssh" and 8*count > (ms+1)*data["mbps"]*1000):
                    raise ValueError(f"invalid capped SSH result on {key}")


def collect(directory, exe, root):
    def read(label):
        return json.loads((directory/f"{label}-1.json").read_text(encoding="utf-8"))

    pressure = read("pressure")
    budget.check(pressure)
    links = {(mode,1):read(mode) for mode in MODES}
    base = links["ssh",1]
    os.sched_setaffinity(0,pressure["cpus"])
    data = host()
    launcher = root/"measure"
    subprocess.run(["cc","-O2","-Wall","-Wextra","-Werror",HERE/"limited.c","-o",launcher],check=True)
    data.update(source=source_hash(ROOT), editor=digest(exe), launcher=digest(launcher),
                scripts={p.name:digest(p) for p in (Path(__file__), HERE/"limited.c", HERE/"fixtures.py",
                    HERE/"terminal.py", HERE/"ssh_link.py", HERE/"budget.py", ROOT/"tools/decoder_rss.c",
                    ROOT/"tools/image_open.py", ROOT/"tools/pty_session.py", ROOT/"tools/format_bench.py")},
                binaries={k:digest(Path(shutil.which(v))) for k,v in
                          (("ssh","ssh"),("sshd",ssh_link.SSHD),("bwrap","bwrap"))},
                columns=terminal.COLUMNS, mbps=base["mbps"], ssh_rtt_ms=base["ssh_rtt_ms"],
                runs=RUNS, warmups=1, limit_mib=LIMIT, rows=[])
    folder = root/"docs"
    folder.mkdir()
    sources = generate(folder)
    data["inputs"] = {key:digest(path) for key,path in sources.items()}
    if any(data[k] != pressure[k] for k in ("source","editor","inputs","cpus")):
        raise ValueError("rerun the local budget test on the same editor and files")
    channels = {k:ssh_link.Link(root/k,data["mbps"],data["ssh_rtt_ms"],k=="ssh-c") for k in MODES}
    for i,(key,path) in enumerate(sources.items()):
        row = dict(id=key,tools={})
        # Alternate which SSH setting runs first. There is no competitor here.
        for mode in (reversed(MODES) if i%2 else MODES):
            terminal.exercise(row,path,[(mode,exe,[],"zlib",True)],launcher,RUNS,i,
                              data["mbps"],channels[mode])
            if row["tools"][mode]["first"]["rgba_sha256"] != pressure["rgba"][key]:
                raise ValueError(f"wrong pixels over SSH on {key}")
        data["rows"].append(row)
        print(key, *(f"{k} {row['tools'][k]['median']['display_ms']:.1f} ms" for k in MODES),flush=True)
    data["negotiated"] = {k:channel.negotiated for k,channel in channels.items()}
    check(data,pressure,links)
    (directory/"limited-ssh-1.json").write_text(json.dumps(data,separators=(",",":"))+"\n",encoding="utf-8")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--output",type=Path,required=True,help="raw directory from suite.py")
    cli.add_argument("--editor",type=Path,default=ROOT/"target/release/cmedit")
    args = cli.parse_args()
    with tempfile.TemporaryDirectory(prefix="limited-link-") as home:
        root = Path(home)
        isolated = environment(root)
        for key in ("RUSTUP_HOME","CARGO_HOME"):
            isolated[key] = os.environ.get(key,str(Path.home()/("."+key.partition("_")[0].lower())))
        os.environ.clear()
        os.environ.update(isolated,OPENBLAS_NUM_THREADS="1")
        collect(args.output.resolve(),args.editor.resolve(),root)


if __name__ == "__main__":
    main()
