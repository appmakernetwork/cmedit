#!/usr/bin/env python3
"""Validate the follow-up SVG measurements, then rebuild the offline report."""
import argparse
import base64
from collections import Counter
import csv
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
from statistics import median
import sys
import tempfile

from PIL import Image

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent/"picture_bench"))
from fixtures import LABELS, SUPPLEMENT, ROOT, effects_case, generate
from format_bench import digest, source_hash
import budget
import collection
import labels
import label_links
import lettering
import limited_ssh
import render
import terminal
from results import METRICS, audit, changes, group, load, measure, pair, require

DEST = ROOT/"docs/benchmarks/svg"
BASE = "d716243f34c0fb4d1bb33242d12c9a258d1d5269"
NAMES = {
    "latin": "Latin control", "child": "Latin child span", "sans": "Noto Sans CJK",
    "serif": "Noto Serif CJK", "mixed": "Two CJK families", "weights": "Regular and bold",
    "aliases": "Family aliases", "entities": "Character references", "grid": "512 distinct characters",
}
TSV = ["normal", "stress", "visual", "colours"]
AUDITS = [f"{mode}-{width}" for mode in ("legacy", "pixels") for width in (256, 64)]
RUNS = [f"{k}-{n}" for k in ("render", "effects", "pressure") for n in (1, 4)]
RUNS += ["labels", "label-links", "collection", "lettering", "local-1", "ssh-1", "ssh-c-1", "limited-ssh-1", "grid-recheck-1"]


def inputs(raw, source):
    """A bundle contains only outputs of the documented commands."""
    blobs = {k:((source or raw)/k).read_bytes() for k in ("before.png", "current.png")}
    for data in blobs.values():
        with Image.open(io.BytesIO(data)) as sample:
            require(sample.format == "PNG" and sample.size == (640,336), "missing sample rendering")
            sample.verify()
    for title, ext in ([(s, ".tsv") for s in TSV + AUDITS + ["swatches"]] + [(s, ".json") for s in RUNS]):
        name = title + ext
        compressed = title not in TSV
        saved = name + (".gz" if compressed else "")
        if source:
            data = (source/name).read_bytes()
            if ext == ".json":
                data = (json.dumps(json.loads(data), separators=(",", ":")) + "\n").encode()
            blobs[saved] = gzip.compress(data, mtime=0) if compressed else data
        else:
            blobs[saved] = (raw/saved).read_bytes()
    return blobs


def rows(path):
    with path.open(encoding="utf-8") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def visuals(directory):
    visual = rows(directory/"visual.tsv")
    require(Counter(r["group"] for r in visual) == dict(
        fixture=4, control=10, labels=9, isolated=4, pairs=80, length=24, decoration=16, paint=20, tiles=6),
        "missing visual controls")
    require(len({(r["group"], r["name"]) for r in visual}) == len(visual), "duplicate visual control")
    label_hashes = {k:hashlib.sha256(data.encode()).hexdigest() for k,data in labels.drawings()}
    for r in visual:
        if r["group"] == "labels":
            require(r["sha256"] == label_hashes[r["name"]] and r["before_rgba"] == r["current_rgba"],
                    "different label controls")
        for k in ("before_rgba", "current_rgba", "librsvg_rgba", "resvg_rgba", "firefox_composited"):
            require(len(r[k]) == 64, f"missing {k} digest")
        require(len(r["sha256"]) == 64 and r["current_notes"] == "-", "incomplete rendering")
        for prefix in ("before", "current"):
            for ref in ("resvg", "librsvg", "firefox"):
                require(all(0 <= float(r[f"{prefix}_{ref}_{bg}"]) <= 100 for bg in (0, 255)), "bad pixel score")
        if r["group"] == "tiles":
            require(r["current_centres"] == r["current_halos"] == "64", "missing ink")
            require(r["sha256"] == hashlib.sha256(effects_case(r["name"]).encode()).hexdigest(), "wrong tile drawing")
    # The substitutions in these diagnostic copies should leave the
    # corresponding renderer's pixels unchanged. Keep the originals.
    keys = {(r["group"],r["name"]):r for r in visual}
    for row in (r for r in visual if r["group"] == "control"):
        name = row["name"]
        if "/outer/" in name:
            original = keys["length", name.replace("/outer/", "/nested/")]
            field = "firefox_composited"
        else:
            original = keys["fixture", name.split("/")[0]]
            field = "firefox_composited" if name == "filters/unfiltered" else "current_rgba"
        require(row[field] == original[field] and row["sha256"] != original["sha256"],
                f"control failed to isolate {name}")
    for fn, count in [("normal", 1339), ("stress", 12448)]:
        probes = rows(directory/(fn+".tsv"))
        for name in ("positions-before", "positions-current"):
            series = [r for r in probes if r["build"] == name]
            require(int(series[0]["probes"]) == sum(int(r["probes"]) for r in series[1:]) == count,
                    "missing geometry probes")
            for r in series:
                for key in ("point", "deg"):
                    a, b, c = (float(r[f"{key}_{k}"]) for k in ("p50", "p95", "max"))
                    require(0 <= a <= b <= c <= 180, "invalid error distribution")
    colours = rows(directory/"colours.tsv")
    require([int(x["total"]) for x in colours] == [20, 6882, 8192] and
            all(0 <= int(x["before_exact"]) <= int(x["total"]) and x["current_exact"] == x["total"]
                for x in colours), "colour probe failed")
    counts = {}
    with tempfile.TemporaryDirectory() as tmp:
        for key in AUDITS:
            path = Path(tmp)/key
            path.write_bytes(gzip.decompress((directory/(key+".tsv.gz")).read_bytes()))
            summary = audit(path)
            baseline = ROOT/"docs/benchmarks/pictures/raw"/("icons-"+key.split("-")[1]+".tsv")
            require(summary["icons"]["hashes"] == audit(baseline)["icons"]["hashes"], "different icon set")
            diff = changes(baseline, path)
            require(diff["count"] == summary["icons"]["valid"], "reference or dimensions changed")
            counts[key] = {k:v for k,v in summary["icons"].items() if k != "hashes"}
    return counts


def read(directory):
    reports = {k:load(directory/(k+".json.gz")) for k in RUNS}
    ref = reports["render-4"]
    shared = reports["pressure-1"]
    require(len(ref["cpus"]) == 4 and len(set(ref["siblings"])) == 4, "check CPU affinity")
    helpers = {}
    for key, record in reports.items():
        for path, digest in record["scripts"].items():
            require(helpers.setdefault(path,digest) == digest, f"different {path} across trials")
        cores = 4 if key.endswith("-4") else 1
        require(record["cpus"] == ref["cpus"][:cores] and record["source"] == ref["source"]
                and all(record[field] == ref[field] for field in ("platform", "cpu", "rustc"))
                and record.get("baseline", BASE) == BASE and record.get("warmups", 1) == 1,
                f"different source, CPU allowance or host in {key}")
    groups = {}
    seen = {}
    for n in (1, 4):
        pressure = reports[f"pressure-{n}"]
        budget.check(pressure)
        require(pressure["editor"] == shared["editor"] and pressure["svgcheck"] == shared["svgcheck"]
                and pressure["inputs"] == shared["inputs"] and pressure["rgba"] == shared["rgba"]
                and pressure["limit_mib"] == 40 and pressure["cycle_limit_mib"] == 48
                and pressure["runs"] == 3 and pressure["repeats"] == 25, "memory comparisons differ")
        for name, keys in [("render", LABELS), ("effects", SUPPLEMENT)]:
            key = f"{name}-{n}"
            report = reports[key]
            render.check(report)
            if name == "render":
                require({r["id"] for r in report["rows"] if "magick" in r} == set(render.AUDIT),
                        "missing ImageMagick controls")
            require(report["runs"] == 12 and report["binaries"] == ref["binaries"]
                    and [r["id"] for r in report["rows"]] == list(keys), "missing SVG comparison")
            groups[key] = []
            for r in report["rows"]:
                identity = r["id"]
                sha = (shared["inputs"][identity] if name == "render" else
                       hashlib.sha256(effects_case(identity).encode()).hexdigest())
                require(sha == r["sha256"], "input changed")
                for engine, d in r["tools"].items():
                    require(seen.setdefault((engine, identity), d["rgba_sha256"]) == d["rgba_sha256"],
                            f"pixel changes between CPU allowances for {identity}")
                result = group("svg", r)
                result["label"] = keys[identity]
                groups[key].append(result)
    text = reports["lettering"]
    lettering.check(text, directory/"visual.tsv")
    require(text["binaries"] == {k:ref["binaries"][k] for k in lettering.ENGINES},
            "different release tools for text")
    groups["path"], groups["straight"] = [], []
    scores = {r["name"]:r for r in rows(directory/"visual.tsv") if r["group"] == "pairs"}
    for item in text["rows"]:
        family, shape, word = item["id"].split("/")
        proof = scores[item["id"]]
        values = {}
        for key, tool in item["tools"].items():
            passed = key == "resvg" or all(float(proof[f"{key}_{other}_{bg}"]) <= 1
                                          for other in ("resvg", "firefox") for bg in (0,255))
            values[key] = measure("svg", tool, eligible=passed)
        case = dict(id=item["id"], label=f"{word} · {family} · {shape}", tools=values)
        groups["straight" if shape == "straight" else "path"].append(case)
    lab = reports["labels"]
    labels.check(lab)
    require(lab["runs"] == 12 and lab["repeats"] == 20 and set(lab["links"]) == set(limited_ssh.MODES)
            and lab["editors"][1] == shared["editor"] and lab["adapters"][1] == shared["svgcheck"],
            "inconsistent label run")
    sweep = reports["collection"]
    collection.check(sweep)
    require(sweep["editor"] == shared["editor"] and sweep["svgcheck"] == shared["svgcheck"]
            and all(sweep["fonts"][file] == sha for file,sha in lab["fonts"].items()),
            "font collections or reader changed between tests")
    groups["labels"] = []
    for r, (key, text) in zip(lab["rows"], labels.drawings(), strict=True):
        require(r["input"] == hashlib.sha256(text.encode()).hexdigest(), "different label drawing")
        if key == "grid":
            require(sweep["controls"]["sans-4e00"] == dict(input=r["input"], rgba=r["rgba"]),
                    "different font reader control")
        groups["labels"].append(dict(id=key, label=NAMES[key], tools={k:measure("kitty", t) for k,t in r["tools"].items()}))
    remote = reports["label-links"]
    label_links.check(remote,lab)
    for mode in limited_ssh.MODES:
        groups["labels-"+mode] = [
            dict(id=r["id"], label=NAMES[r["id"]],
                 tools={k:measure("kitty", t) for k,t in r["results"][mode].items()})
            for r in remote["rows"]]
    links = {}
    for mode in ("local", *limited_ssh.MODES):
        record = reports[mode+"-1"]
        terminal.check(record)
        require(record["runs"] == (12 if mode == "local" else 8)
                and [record["binaries"][e] for e in ("before", "current")] == lab["editors"]
                and [record["before_svgcheck"], record["svgcheck"]] == lab["adapters"],
                "viewer versions do not match")
        for r in record["rows"]:
            require(shared["inputs"][r["id"]] == r["sha256"], "wrong terminal input")
            if r["mode"] != "cells":
                require(shared["rgba"][r["id"]] == r["checked_view"], "wrong displayed pixels")
        require(all(record["binaries"][k] == reports["local-1"]["binaries"][k] for k in ("chafa","timg")),
                "viewer binary changed")
        if mode == "local":
            require(set(record["inputs"]) == set(terminal.SVG), "missing terminal workloads")
            notes = {r["id"]:r["before_notes"] for r in record["rows"] if r["mode"] == "kitty"}
            for m in ("kitty", "cells"):
                groups[m] = [group(m, r, viewport_notes=notes[r["id"]]) for r in record["rows"] if r["mode"] == m]
        else:
            require(set(record["inputs"]) == {"calculator", "chart", "curves", "graph", "radial", "joy", "grid"}
                    and all(record["binaries"][k] == sha for k,sha in lab["ssh"].items())
                    and record["ssh_compress"] == (mode == "ssh-c") and record["mbps"] == lab["mbps"] == 10
                    and record["ssh_rtt_ms"] == lab["rtt_ms"] == 40 and record["negotiated"] == lab["links"][mode],
                    "different network conditions")
            groups[mode] = [group(mode,r) for r in record["rows"]]
            links[mode,1] = record
    limited_ssh.check(reports["limited-ssh-1"], shared, links)
    # Preserve the original eight rounds. This is a separate repeat of
    # the case where the remote CPU result was worse than the old build.
    repeat = reports["grid-recheck-1"]
    terminal.check(repeat)
    first = links["ssh",1]
    require(repeat["runs"] == 16 and repeat["inputs"] == {"grid":first["inputs"]["grid"]}
            and all(first[k] == repeat[k] for k in ("binaries", "flags", "negotiated", "mbps",
                                                     "ssh_rtt_ms", "ssh_compress", "svgcheck", "before_svgcheck")),
            "different grid recheck conditions")
    initial = next(r for r in first["rows"] if r["id"] == "grid")
    again, = repeat["rows"]
    require(all(initial["tools"][k]["first"] == t["first"] for k,t in again["tools"].items()),
            "different grid frames")
    groups["grid-recheck"] = [group("ssh",again)]
    return groups, reports


def previous(reports):
    """Join both studies by executable and by drawing, never by filename alone."""
    root = ROOT/"docs/benchmarks/pictures/raw"
    local = reports["local-1"]
    earlier = load(root/"terminal-1.json")
    require(local["before_svgcheck"] == earlier["svgcheck"] and
            local["binaries"]["before"] == earlier["binaries"]["current"] and
            all(local["binaries"][k] == earlier["binaries"][k] for k in ("chafa", "timg")),
            "different starting editor or viewer")
    for n in (1, 4):
        prior = load(root/f"svg-{n}.json")
        record = reports[f"render-{n}"]
        require(record["binaries"]["before"] == prior["binaries"]["current"] and
                all(record["binaries"][k] == prior["binaries"][k] for k in ("librsvg", "resvg", "magick") if k in prior["binaries"]),
                "different starting SVG adapter or reference programs")
        for old, current in zip(prior["rows"], record["rows"], strict=True):
            require((old["id"], old["sha256"]) == (current["id"], current["sha256"]) and
                    old["tools"]["current"]["rgba_sha256"] == current["tools"]["before"]["rgba_sha256"],
                    "the baseline has different input or output")


def swatches(directory):
    """Compare byte-exact RGBA first. Then compare both browser backgrounds."""
    total, summary = {}, {}
    with gzip.open(directory/"swatches.tsv.gz", "rt", encoding="utf-8") as f:
        for row in csv.DictReader(f, delimiter="\t"):
            rgba = bytes.fromhex(row["current_rgba"])
            require(len(rgba) == 4 and row["expected_rgba"] == row["current_rgba"]
                    and len(bytes.fromhex(row["before_rgba"])) == 4, "bad RGBA sample")
            counts = total.setdefault(row["group"], [0,0])
            counts[0] += 1
            counts[1] += row["before_rgba"] == row["current_rgba"]
            delta = 0
            for bg, name in ((255,"white"), (0,"black")):
                cols = bytes.fromhex(row["firefox_"+name+"_rgb"])
                require(len(cols) == 3, "bad composited colour")
                for c, observed in zip(rgba[:3], cols):
                    expected = bg + round((c-bg)*rgba[3]/255)
                    delta = max(delta, abs(expected-observed))
            stats = summary.setdefault(row["space"], [0,0,0,0])
            stats[0] += 1
            stats[1] += delta == 0
            stats[2] += delta <= 1
            stats[3] = max(delta, stats[3])
    require(total == {r["group"]:[int(r[k]) for k in ("total","before_exact")]
                      for r in rows(directory/"colours.tsv")}, "missing swatch")
    stream = io.StringIO()
    out = csv.writer(stream, lineterminator="\n")
    out.writerow(["space", "swatches", "exact_on_both", "within_one_on_both", "max_channel_difference"])
    for name, values in summary.items():
        out.writerow([name, *values])
    return stream.getvalue()


def fidelity(directory):
    """Keep per-renderer results, including empty or ambiguous controls."""
    stream = io.StringIO()
    out = csv.writer(stream, lineterminator="\n")
    out.writerow(["group", "reference", "cases", "nonempty_reference", "before_pass", "current_pass",
                  "before_median_pct", "current_median_pct", "current_max_pct"])
    visual = rows(directory/"visual.tsv")
    for name in dict.fromkeys(r["group"] for r in visual):
        if name == "control":
            continue
        group_rows = [r for r in visual if r["group"] == name]
        batches = [(name, group_rows)] if name != "length" else [
            (f"length-{label}", [r for r in group_rows if ("/nested/" in r["name"]) == nested])
            for label,nested in (("ordinary",False), ("nested",True))]
        for test, items in batches:
            for ref in ("firefox", "resvg", "librsvg"):
                def scores(version):
                    return [max(float(r[f"{version}_{ref}_{bg}"]) for bg in (0,255)) for r in items]
                before, current = scores("before"), scores("current")
                out.writerow([test, ref, len(items), sum(int(r[ref+"_ink"]) for r in items),
                              sum(x <= 1 for x in before), sum(x <= 1 for x in current),
                              f"{median(before):.6f}", f"{median(current):.6f}", f"{max(current):.6f}"])
    return stream.getvalue()


def memory(reports):
    stream = io.StringIO()
    out = csv.writer(stream, lineterminator="\n")
    out.writerow(["experiment", "opens", "limit_mib", "initial_rss_kib", "peak_rss_kib",
                  "peak_virtual_kib", "first_close_rss_kib", "last_close_rss_kib"])
    def session(name, data):
        rows_in = data["rows"]
        readings = [data["initial"]] + [r[k] for r in rows_in for k in ("opened", "closed")]
        out.writerow([name, len(rows_in), data["limit_mib"], data["initial"][3],
                      max(max(v[2:]) for v in readings), max(v[0] for v in readings),
                      rows_in[0]["closed"][3], rows_in[-1]["closed"][3]])
    for key in ("pressure-1", "pressure-4"):
        for cycle in reports[key]["cycles"]:
            session(key, cycle)
    for key in ("labels", "collection"):
        session(key, reports[key]["cycle"])
    return stream.getvalue()


def tables(groups):
    metrics = io.StringIO()
    table = csv.writer(metrics, lineterminator="\n")
    table.writerow(["experiment", "drawing", "program", "eligible", *METRICS, "bytes"])
    summary = []
    for test, items in groups.items():
        if test.startswith(("render", "effects")):
            ours, peers = "current", ("before", "resvg", "librsvg")
        elif test in ("path", "straight"):
            ours, peers = "current", ("before", "resvg")
        elif test.startswith("labels"):
            ours, peers = "current", ("before",)
        elif test == "cells":
            ours, peers = "current", ("before", "chafa", "timg")
        else:
            ours, peers = "current-zlib", ("before-zlib", "chafa", "timg")
        for item in items:
            for name, data in item["tools"].items():
                table.writerow([test, item["id"], name, int(data["eligible"]),
                                *[f"{data[k]:.5f}" for k in METRICS], data["bytes"]])
        for other in peers:
            paired = items
            if other in ("chafa", "timg"):
                paired = [r for r in items if all(r["tools"][k]["eligible"] for k in ("chafa", "timg"))]
            sets = [(test, paired)]
            if test.startswith("labels"):
                sets.append((test+"-cjk", [r for r in paired if r["id"] not in ("latin", "child")]))
            for group_name, subset in sets:
                for metric in METRICS:
                    result = pair(subset, ours, other, metric)
                    summary.append(dict(test=group_name, reference=other, metric=metric, **{
                        k: round(v, 6) if isinstance(v,float) else v for k,v in result.items()}))
    totals = io.StringIO()
    writer = csv.DictWriter(totals, fieldnames=summary[0].keys(), lineterminator="\n")
    writer.writeheader()
    writer.writerows(summary)
    return {"medians.csv":metrics.getvalue(), "summary.csv":totals.getvalue()}


def chart(groups, reports, blobs):
    # Only the checked medians go into the page. Preserve failed comparisons
    # in the data so the reader can see the reason a bar is absent.
    series = {}
    for key, items in groups.items():
        rows_out = []
        for item in items:
            values = {name:[round(v[m],5) for m in METRICS] if v["eligible"] else None
                      for name,v in item["tools"].items()}
            rows_out.append(dict(id=item["id"], label=item["label"], values=values))
        series[key] = rows_out
    for row, raw in zip(series["labels"], reports["labels"]["rows"], strict=True):
        row["old_cap"] = raw["before_capped"]
    for key, items in groups.items():
        # Keep a common set for all named programs. Show no earlier bar
        # if that build failed on even one drawing in this set.
        if key.startswith(("render", "effects")):
            required = ("current", "resvg", "librsvg")
        elif key in ("path", "straight"):
            required = ("current", "resvg")
        elif key in ("kitty", "ssh", "ssh-c"):
            required = ("current-zlib", "chafa", "timg")
        else:
            required = ()
        matched = [r["tools"] for r in items if all(r["tools"][n]["eligible"] for n in required)]
        if len(matched) < 2:
            continue
        values = {}
        for name in dict.fromkeys(n for group in matched for n in group):
            if all(name in r and r[name]["eligible"] for r in matched):
                values[name] = [round(median(r[name][metric] for r in matched), 5) for metric in METRICS]
            else:
                values[name] = None
        series[key].insert(0, dict(id="median", label=f"Median of {len(matched)} drawings", values=values,
                                   count=len(matched), total=len(items)))
    html = (HERE/"chart.html.in").read_text(encoding="utf-8")
    for version in ("before", "current"):
        html = html.replace("@"+version+"@", base64.b64encode(blobs[version+".png"]).decode())
    return html.replace("@series@", json.dumps(series, separators=(",", ":")).replace("<", "\\u003c"))


def replay(reports, raw):
    """Verify export bytes and pixels at all four CPU allowances outside the timing loop."""
    saved = os.sched_getaffinity(0)
    cpus = reports["render-4"]["cpus"]
    require(set(cpus) <= saved, "replay needs the recorded CPUs")
    adapter = ROOT/"target/release/examples/format_io"
    with tempfile.TemporaryDirectory(prefix="verify-svg-") as tmp:
        folder = Path(tmp)/"documents"
        folder.mkdir()
        paths = generate(folder, [*LABELS, *SUPPLEMENT])
        cases = [r for k in ("render-4","effects-4","lettering") for r in reports[k]["rows"]]
        for i,(row, data, _) in enumerate(lettering.inputs(raw/"visual.tsv")):
            path = paths[row["name"]] = folder/f"label-{i}.svg"
            path.write_bytes(data)
        for item in cases:
            require(digest(paths[item["id"]]) == item["sha256"], "different source "+item["id"])
        try:
            for count in range(1,len(cpus)+1):
                os.sched_setaffinity(0,cpus[:count])
                for item in cases:
                    key = item["id"]
                    _, actual = render.execute([adapter,"svg",paths[key].name],folder)
                    reference = item["tools"]["current"]
                    require(all(actual[k] == reference[k] for k in ("sha256", "rgba_sha256", "size")),
                            f"PNG changed for {key} on {count} CPUs")
                print(f"Matched {len(cases)} PNG exports and rasters on CPUs {cpus[:count]}",flush=True)
        finally:
            os.sched_setaffinity(0,saved)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--directory", type=Path, default=DEST)
    p.add_argument("--live", action="store_true", help="also compare the editor sources and local release executables")
    p.add_argument("--replay", action="store_true", help="repeat PNG and raster checks on one to four CPUs")
    choice = p.add_mutually_exclusive_group(required=True)
    choice.add_argument("--collect", type=Path, help="pack completed logs and recreate summary files")
    choice.add_argument("--check", action="store_true", help="check recorded data without running the editors")
    args = p.parse_args()
    raw = args.directory/"raw"
    blobs = inputs(raw, args.collect)
    with tempfile.TemporaryDirectory() as tmp:
        for name, value in blobs.items():
            (Path(tmp)/name).write_bytes(value)
        groups, reports = read(Path(tmp))
        # Rebuilds on another host can have different compiler and package
        # hashes. Require an exact join for the two checked-in releases.
        if args.directory.resolve() == DEST.resolve():
            previous(reports)
        if args.live or args.replay:
            release = ROOT/"target/release"
            controls = reports["pressure-1"]
            require(source_hash(ROOT) == controls["source"] and digest(release/"cmedit") == controls["editor"]
                    and digest(release/"examples/svgcheck") == controls["svgcheck"]
                    and digest(release/"examples/format_io") == reports["render-1"]["binaries"]["current"],
                    "the working tree or release programs differ from the measurements")
        audits = visuals(Path(tmp))
        if args.replay:
            replay(reports, Path(tmp))
        files = tables(groups)
        files["visual.csv"] = fidelity(Path(tmp))
        files["firefox-colours.csv"] = swatches(Path(tmp))
        files["memory.csv"] = memory(reports)
    files["comparison.html"] = chart(groups, reports, blobs)
    files["raw.sha256"] = "".join(f"{hashlib.sha256(b).hexdigest()}  raw/{k}\n" for k,b in sorted(blobs.items()))
    sample = (DEST if args.collect else args.directory)/"sample.svg"
    files["raw.sha256"] += f"{digest(sample)}  sample.svg\n"
    if args.collect:
        raw.mkdir(parents=True, exist_ok=True)
        if sample.resolve() != (args.directory/"sample.svg").resolve():
            (args.directory/"sample.svg").write_bytes(sample.read_bytes())
        for name, value in blobs.items():
            (raw/name).write_bytes(value)
    for name, value in files.items():
        file = args.directory/name
        if args.check:
            require(file.read_text(encoding="utf-8") == value, "stale report "+name)
        else:
            file.write_text(value, encoding="utf-8")
    print(f"Verified {len(blobs)} inputs and {len(files)} summaries")
    for title, result in audits.items():
        print(title, result)


if __name__ == "__main__":
    main()
