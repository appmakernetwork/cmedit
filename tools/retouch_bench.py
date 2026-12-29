"""Alternate two release builds of the same 12 MP layered retouch example."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile


def run(binary, scene):
    with tempfile.TemporaryDirectory(prefix="cmedit-retouch-") as home:
        env = {"HOME": home, "XDG_CONFIG_HOME": home, "XDG_CACHE_HOME": home}
        with subprocess.Popen([binary, scene], env=env, cwd=home, stdout=subprocess.PIPE,
                              text=True) as child:
            fields = child.stdout.read().split()
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
            if child.returncode != 0:
                raise RuntimeError(f"{binary} exited with {child.returncode}")
    return {"total_ms": float(fields[4][:-2]), "median_ms": float(fields[6][:-2]),
            "steps": int(fields[8]), "vectors": int(fields[10]), "hash": fields[12],
            "peak_mib": usage.ru_maxrss / 1024}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path, nargs="?",
                        default=Path("target/release/examples/retouch_bench"))
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    if platform.system() != "Linux" or args.runs < 1:
        parser.error("requires Linux and a positive run count")
    binaries = {"before": args.before.resolve(), "after": args.after.resolve()}
    hashes = {key: hashlib.sha256(path.read_bytes()).hexdigest()
              for key, path in binaries.items()}
    if len(set(hashes.values())) < 2:
        parser.error("supply two different builds")
    report = {"sha256": hashes, "platform": platform.platform(), "scenes": {}}
    for scene in ("plain", "dots", "outlines"):
        samples = {key: [] for key in binaries}
        for i in range(args.runs):
            for key in (list(binaries) if i % 2 == 0 else list(reversed(binaries))):
                samples[key].append(run(binaries[key], scene))
        all_runs = samples["before"] + samples["after"]
        for field in ("vectors", "hash"):
            if len({r[field] for r in all_runs}) != 1:
                raise AssertionError((scene, field, samples))
        report["scenes"][scene] = samples
        for key, data in samples.items():
            mid = {field: statistics.median(row[field] for row in data)
                   for field in ("total_ms", "peak_mib", "steps")}
            print(f"{scene:9} {key:6} {mid['total_ms']:9.3f} ms  "
                  f"{mid['peak_mib']:6.2f} MiB peak  {mid['steps']} undo steps  "
                  f"hash {data[0]['hash']}", flush=True)
    if args.json:
        args.json.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
