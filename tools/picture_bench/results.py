"""Read the recorded trials, verify joins across experiments and compare like outputs."""
from collections import Counter
import csv
import gzip
import json
from statistics import median
import sys

from fixtures import HERE, LABELS, ROOT
import budget
import format_bench
import icon_render
import limited_ssh
import native
import render
import suite
import terminal
from format_bench import BASE, digest, source_hash
from svg_external import FIELDS
sys.path.insert(0, str(HERE.parent/"codec_bench"))
import png_compare as png

DEST = ROOT/"docs/benchmarks/pictures"
ENGINES = {
    "current": "CMeDit", "before": "CMeDit b5f9d45",
    "resvg": "resvg 0.45.1", "resvg-51": "resvg 0.51.0", "librsvg": "librsvg", "current-zlib": "CMeDit",
    "before-zlib": "CMeDit b5f9d45", "chafa": "Chafa", "timg": "timg",
    "editor": "CMeDit open", "cmedit": "CMeDit decoder", "image": "image → RGBA",
    "png": "png → RGBA", "native": "image native", "png-native": "png native",
    "magick": "ImageMagick", "djpeg":"djpeg", "pngtopnm":"pngtopnm",
    "ssh":"CMeDit · SSH compression off", "ssh-c":"CMeDit · SSH compression on",
}
TESTS = {"native":"SVG to pixels", "svg":"SVG to PNG", "icons":"256 px icons", "kitty":"Terminal graphics",
         "cells":"Terminal cells", "ssh":"OpenSSH", "ssh-c":"OpenSSH -C",
         "limited":"SSH with 40 MiB",
         "file":"Open PNG", "bytes":"PNG from memory", "jpeg":"Full JPEG", "raster":"Raw pixel output"}
METRICS = ("ms", "cpu_ms", "peak_mib")
UNITS = {"ms":"Elapsed ms", "cpu_ms":"CPU ms", "peak_mib":"Peak MiB", "bytes":"Bytes",
         "preview_ms":"Preview ms", "heap_mib":"Heap peak MiB", "live_mib":"Live heap MiB",
         "parse_ms":"Parse ms", "raster_ms":"Paint ms"}
PICTURES = {"photo-420.jpg":"JPEG 4:2:0", "photo-prog.jpg":"Progressive JPEG",
            "large.jpg":"Large JPEG", "photo.png":"Painting PNG", "screen.png":"Interface PNG",
            "large.png":"Large PNG"}
JPEG_NAMES = {**PICTURES, "photo-444.jpg":"JPEG 4:4:4", "gray.jpg":"Grayscale JPEG",
              "iss036e036451.jpg":"Aegean Sea", "iss040e063570.jpg":"Florida at night"}
DRAWINGS = {**LABELS, "curves":"2,250 repeated curves", "unused":"52,000 unused definitions"}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def load(path):
    with (gzip.open if path.suffix == ".gz" else open)(path, "rt", encoding="utf-8") as f:
        return json.load(f)


def clear(a, b):
    """Require both a 10% median reduction and lower values in 5/6 of paired rounds."""
    if len(a) != len(b) or not a:
        raise ValueError("inconsistent number of rounds")
    return 10*median(a) <= 9*median(b) and 6*sum(x < y for x,y in zip(a,b)) >= 5*len(a)


def decision(a, b, metric):
    x, y = a["trials"][metric], b["trials"][metric]
    return -1 if clear(x, y) else 1 if clear(y, x) else 0


def leader(test):
    return {"kitty":"current-zlib", "ssh":"current-zlib", "ssh-c":"current-zlib",
            "limited":"ssh", "file":"editor", "bytes":"cmedit", "jpeg":"cmedit"}.get(test, "current")


def name(test, key):
    if test == "kitty" and key in ("current", "before"):
        return ENGINES[key]+" raw"
    if test == "file" and key == "cmedit":
        return "CMeDit read-all"
    return ENGINES[key]


def pair(rows, ours, peer, metric):
    pairs = [(row["tools"][ours], row["tools"][peer]) for row in rows if peer in row["tools"]
             and row["tools"][peer]["eligible"] and row["tools"][ours]["eligible"]]
    if not pairs:
        raise ValueError(f"no comparable trials for {ours} and {peer}")
    counts = Counter(decision(a, b, metric) for a, b in pairs)
    ratios = [b[metric]/a[metric] for a,b in pairs]
    trials = sum(len(a["trials"][metric]) for a,b in pairs)
    faster = sum(x < y for a,b in pairs
                 for x,y in zip(a["trials"][metric], b["trials"][metric], strict=True))
    return dict(total=len(pairs), wins=counts[-1], losses=counts[1], close=counts[0],
                lower=sum(x>1 for x in ratios), ratio=median(ratios), lower_trials=faster, trials=trials,
                ours=median(a[metric] for a,b in pairs), other=median(b[metric] for a,b in pairs),
                reduction=median(100*(1-1/x) for x in ratios))


def measure(test, record, eligible=True):
    raw = record["samples"]
    cli = test in ("svg", "icons", "raster")
    decoder = test in ("file", "bytes", "jpeg", "native")
    # Keep the raw values for paired decisions, before rounding to display units.
    columns = (0, 1, 2) if cli or decoder else (0, 3, 1)
    trials = {key:[v[i] for v in raw] for key, i in zip(METRICS, columns, strict=True)}
    scales = (1e6, 1e3 if cli else 1e6, 1024) if cli or decoder else (1, 1, 1)
    result = {key:median(trials[key])/d for key,d in zip(METRICS, scales, strict=True)}
    result.update(trials=trials, eligible=eligible, q1_ms=record["median"]["q1_ms"],
                  q3_ms=record["median"]["q3_ms"])
    if test == "raster":
        image = record["validation"]
        result.update(bytes=record["bytes"],size=[image["width"],image["height"]])
    elif cli:
        result.update(bytes=record["file_bytes"], size=record["size"])
    elif decoder:
        result.update(heap_mib=record["peak_bytes"]/2**20, live_mib=record["live_bytes"]/2**20)
        if test == "native":
            result.update(parse_ms=record["median"]["parse_ms"], raster_ms=record["median"]["raster_ms"])
            trials.update(parse_ms=[v[3] for v in raw], raster_ms=[v[4] for v in raw])
        else:
            result["channels"] = record["validation"]["channels"]
    else:
        meta = record["first"]
        result.update(bytes=record["median"]["bytes"], preview_ms=record["median"]["preview_ms"],
                      preview_bytes=record["median"]["preview_bytes"], previews=record["median"]["previews"])
        if test == "cells":
            result.update(blocks=meta["blocks"], lines=meta["rows"])
        else:
            result.update(size=[meta["width"],meta["height"]], encoding=meta["encoding"])
    return result


def group(test, source, *, viewport_notes=None):
    code = source.get("id", source.get("file"))
    if test == "raster":
        label = source["label"]
    elif test == "jpeg":
        label = JPEG_NAMES.get(code, "Kodak "+code[5:7]+(" baseline" if "-base" in code else " progressive"))
    elif test in ("file", "bytes"):
        label = png.EXTRA.get(code, "Kodak "+code[5:7])
    else:
        label = DRAWINGS.get(code, PICTURES.get(code, code))
    results = {}
    for k, record in source.get("tools", source.get("results")).items():
        eligible = True
        if test == "svg" and k in ("current", "before"):
            eligible = all(map(render.passes, source["comparisons"][k].values()))
        if test == "native" and k != "current":
            eligible = render.passes(source["error"][k])
        if test in ("kitty", "ssh", "ssh-c") and k in ("chafa", "timg", "before", "before-zlib"):
            proof = source["thumbnail"]["before-zlib" if k == "before" else k]
            render.check_comparison(proof, None, None)
            eligible = render.passes(proof)
        # A terminal-cell sample has no full raster of its own. Carry
        # warnings from the matching editor's fitted viewport as well.
        if k.startswith("before") and (source.get("before_notes", "-") != "-"
                                       or viewport_notes not in (None,"-")):
            eligible = False
        results[k] = measure(test, record, eligible)
    return dict(id=code, label=label, sha=source["sha256"], tools=results)


def audit(tsv):
    with tsv.open(encoding="utf-8") as f:
        table = csv.DictReader(f, delimiter="\t")
        require(table.fieldnames == FIELDS, "unexpected SVG audit header")
        rows = list(table)
    result = {}
    for key in sorted({r["set"] for r in rows}):
        items = [r for r in rows if r["set"] == key]
        unique = {}
        for r in items:
            require(len(r["sha256"]) == 64, "invalid corpus digest")
            data = {field:v for field,v in r.items() if field != "file"}
            require(unique.setdefault(r["sha256"],data) == data, "different scores for the same artwork")
        valid = [r for r in unique.values() if not r["notes"].startswith("error ")]
        mismatches = []
        for ref in ("resvg", "librsvg", "between"):
            failed = set()
            for r in valid:
                for bg in ("white", "dark"):
                    pct = float(r[ref+"_"+bg])
                    require(0 <= pct <= 100, "invalid pixel mismatch")
                    if pct > 1:
                        failed.add(r["sha256"])
            mismatches.append(failed)
        a, b, disagreement = mismatches
        result[key] = dict(paths=len(items), unique=len(unique), valid=len(valid),
                           pass_both=len(valid)-len(a|b), miss_both=len(a&b),
                           warn=sum(r["notes"] != "-" for r in valid), different=len(disagreement),
                           eligible=sum(icon_render.eligibility(r) is None for r in valid), hashes=set(unique))
    return result


def changes(before, after):
    """Count gains and losses only for the same icon, dimensions and reference scores."""
    def icons(file):
        with file.open(encoding="utf-8") as stream:
            return {r["sha256"]:r for r in csv.DictReader(stream,delimiter="\t")
                    if r["set"]=="icons" and r["resvg_white"]}

    def fits(row):
        return all(float(row[ref+"_"+bg]) <= 1 for ref in ("resvg","librsvg") for bg in ("white","dark"))

    a, b = icons(before), icons(after)
    fields = ("width","height","between_white","between_dark")
    pairs = [(a[k],b[k]) for k in a.keys() & b.keys() if all(a[k][f]==b[k][f] for f in fields)]
    return dict(count=len(pairs),gain=sum(not fits(x) and fits(y) for x,y in pairs),
                lost=sum(fits(x) and not fits(y) for x,y in pairs),
                prior=sum(x["notes"]!="-" for x,y in pairs), warnings=sum(y["notes"]!="-" for x,y in pairs))


def photo_matches(previous, current):
    """Compare only full-size shared inputs, never scaled JPEG previews or a changed source."""
    old = {(r["file"],r["sha256"]):r for r in previous if r["scale"] == 1}
    pairs = [(r,old[r["file"],r["sha256"]]) for r in current if (r["file"],r["sha256"]) in old]
    return len(pairs), sum(all(a["results"][k]["sha256"] == b["results"][k]["sha256"]
                               for k in ("image","cmedit")) for a,b in pairs)


def records(root, live=False):
    """A release comparison must be internally complete even after the source moves on."""
    data, groups, diagrams, terminal_runs = {}, {}, {}, {}
    pressure, retention, png_runs, libraries, jpeg_runs = {}, {}, {}, {}, {}
    for n in (4, 1):
        diagrams[n] = load(root/f"svg-{n}.json")
        libraries[n] = load(root/f"native-{n}.json")
        jpeg_runs[n] = load(root/f"jpeg-file-{n}.json")
        pressure[n] = load(root/f"pressure-{n}.json")
        retention[n] = load(root/f"retention-{n}.json")
        terminal_runs[n] = load(root/f"terminal-{n}.json")
        for mode in ("file", "bytes"):
            png_runs[mode,n] = load(root/f"png-{mode}-{n}.json")
    links = {(mode,n):load(root/f"{mode}-{n}.json") for mode in ("ssh","ssh-c") for n in (4,1)}
    icons = load(root/"icons-1.json.gz")
    anchor = diagrams[4]
    affinity = anchor["cpus"]
    require(len(affinity) == len(set(affinity)) == len(set(anchor["siblings"])) == 4, "incorrect core count")
    if live:
        require(source_hash(ROOT) == anchor["source"], "editor source differs from the recorded run")
    seen_inputs, seen_outputs, scripts = {}, {}, {}

    def identity(report, n):
        require(report["cpus"] == affinity[:n] and report["platform"] == anchor["platform"]
                and report.get("cpu", report.get("model")) == anchor["cpu"]
                and report["rustc"] == anchor["rustc"] and report.get("baseline", BASE) == BASE
                and report.get("source", report.get("cmedit")) == anchor["source"], "inconsistent test host or source")
        for field in ("scripts", "helpers", "sources"):
            for file, sha in report.get(field, {}).items():
                require(scripts.setdefault(file,sha) == sha, f"script changed between results: {file}")
        require(report.get("warmups", 1) == 1, "expected one preflight")

    def join(file, sha, rgba=None):
        require(seen_inputs.setdefault(file,sha) == sha, f"mismatched inputs for {file}")
        if rgba:
            require(seen_outputs.setdefault(file,rgba) == rgba, f"mismatched pixels for {file}")

    for n in (4, 1):
        drawings = diagrams[n]
        identity(drawings,n)
        render.check(drawings)
        require(drawings["runs"] == 12 and [r["id"] for r in drawings["rows"]] == list(LABELS), "missing SVGs")
        for k in render.RENDERERS:
            require(drawings["binaries"][k] == anchor["binaries"][k], "SVG executables changed")
        for row in drawings["rows"]:
            join(row["id"],row["sha256"])
            for key, result in row["tools"].items():
                join(("svg", row["id"], key),row["sha256"], result["rgba_sha256"])
        groups["svg",n] = [group("svg",r) for r in drawings["rows"]]
        require(all(r["tools"]["current"]["eligible"] for r in groups["svg",n]), "unqualified current SVG")
        same_crate = libraries[n]
        identity(same_crate,n)
        native.check(same_crate)
        require(same_crate["binaries"] == libraries[4]["binaries"] and same_crate["runs"] == 12 and
                [r["id"] for r in same_crate["rows"]] == list(LABELS), "missing native comparisons")
        for r in same_crate["rows"]:
            for k in native.TOOLS:
                key = ("svg", r["id"], k) if k == "current" else ("native", r["id"], k)
                join(key, r["sha256"],r["tools"][k]["sha256"])
        groups["native",n] = [group("native",r) for r in same_crate["rows"]]
        low = pressure[n]
        identity(low,n)
        budget.check(low)
        require((low["runs"], low["repeats"], low["limit_mib"], low["cycle_limit_mib"]) == (3,5,40,48),
                "changed memory experiment")
        require(low["editor"] == terminal_runs[n]["binaries"]["current"] and
                low["svgcheck"] == terminal_runs[n]["svgcheck"], "memory test ran another build")
        for k,sha in low["inputs"].items():
            join(k, sha, low["rgba"][k])
        longer = retention[n]
        identity(longer,n)
        budget.check(longer)
        require((longer["runs"], longer["repeats"]) == (1,25) and
                all(longer[k]==low[k] for k in ("editor","svgcheck","inputs","rgba","limit_mib","cycle_limit_mib")),
                "the 100-open session must repeat the original conditions")
    require({r["id"] for r in anchor["rows"] if "magick" in r} == set(render.AUDIT), "missing ImageMagick audit")
    local = {r["id"]: r for r in terminal_runs[4]["rows"] if r["mode"] == "kitty"}
    sessions = {(None,n):run for n,run in terminal_runs.items()}
    sessions.update(links)
    for (link,n), run in sessions.items():
        identity(run,n)
        terminal.check(run)
        if link:
            expected = suite.SSH_SVGS if n == 1 else suite.SSH_CASES
            require(run["ssh_compress"] == (link == "ssh-c") and
                    run["negotiated"]["compression"].startswith("zlib") == (link == "ssh-c")
                    and run["negotiated"]["cipher"] == links["ssh",4]["negotiated"]["cipher"],
                    "unexpected SSH options")
            require(run["binaries"] == links["ssh",4]["binaries"], "SSH programs changed")
        else:
            expected = terminal.CASES
        require(set(run["inputs"]) == set(expected), "missing terminal inputs")
        require(run["runs"] == (suite.SSH_RUNS if link else 12), "missing terminal rounds")
        require((run["mbps"],run.get("ssh_rtt_ms")) == ((suite.MBPS,suite.RTT) if link else (0,None)),
                "inconsistent SSH settings")
        for key, sha in terminal_runs[4]["binaries"].items():
            require(run["binaries"][key] == sha, "viewer changed between trials")
        for k in ("svgcheck", "before_svgcheck"):
            require(run[k] == terminal_runs[4][k], "SVG viewport adapter changed")
        for row in run["rows"]:
            mode = link or row["mode"]
            picture = row["tools"]["current-zlib"]["first"]["rgba_sha256"] if mode != "cells" else None
            if picture is not None:
                reference = local[row["id"]]
                require(row["thumbnail"] == reference["thumbnail"] and
                        all(tool["first"] == reference["tools"][k]["first"] for k,tool in row["tools"].items()),
                        f"{mode} graphics differ from the four-core PTY on {row['id']}")
            join(row["id"], row["sha256"], picture)
            notes = local[row["id"]].get("before_notes") if mode == "cells" else None
            groups.setdefault((mode,n),[]).append(group(mode,row,viewport_notes=notes))
    capped = root/"limited-ssh-1.json"
    if capped.is_file():
        run = load(capped)
        identity(run,1)
        limited_ssh.check(run,pressure[1],links)
        groups["limited",1] = [group("limited",dict(row,sha256=run["inputs"][row["id"]]))
                               for row in run["rows"]]
    for (mode,n), run in png_runs.items():
        identity(run,n)
        png.check(run)
        require(run["mode"] == mode and [r["file"] for r in run["cases"]] == list(png.ALL)
                and run["runs"] == (12 if mode == "file" else 15), "missing PNG trials")
        require(run["binaries"] == png_runs["file",4]["binaries"]
                and run["lock"] == png_runs["file",4]["lock"], "PNG controls changed")
        for row in run["cases"]:
            join(row["file"],row["sha256"])
            join(("decoder",row["file"]),row["sha256"],row["results"]["cmedit"]["sha256"])
        groups[mode,n] = [group(mode,row) for row in run["cases"]]
    for n,run in jpeg_runs.items():
        identity(run,n)
        png.check(run)
        require(run["mode"] == "file" and [r["file"] for r in run["cases"]] == list(png.JPEG)
                and run["runs"] == 12 and run["format"] == "jpeg", "incomplete JPEG controls")
        require(run["binaries"] == png_runs["file",4]["binaries"]
                and run["lock"] == png_runs["file",4]["lock"], "JPEG controls changed")
        for row in run["cases"]:
            join(row["file"],row["sha256"])
            join(("decoder",row["file"]),row["sha256"],row["results"]["cmedit"]["sha256"])
        groups["jpeg",n] = [group("jpeg",r) for r in run["cases"]]
    raster = {}
    for n in (4,1):
        run = raster[n] = load(root/f"raster-{n}.json")
        identity(run,n)
        format_bench.check(run)
        require(run["runs"] == 12 and [r["id"] for r in run["workloads"]] == list(suite.RASTERS)
                and run["sample_columns"] == render.COLUMNS, "missing raster program results")
        for key,build in run["builds"].items():
            require(build["adapter_sha256"] == anchor["binaries"][key] and
                    build["cmedit_sha256"] == terminal_runs[n]["binaries"][key], "raster build changed")
        for r in run["workloads"]:
            expected = {"before","current","magick"}
            if r["id"] != "png-ui":
                expected.add("djpeg" if r["file"].endswith(".jpg") else "pngtopnm")
            require(set(r["tools"]) == expected and all(t["validation"]["max_error"] == 0
                    for t in r["tools"].values()), "different raster picture")
            require(r["tools"]["current"]["sha256"] == r["tools"]["magick"]["sha256"],
                    f"ImageMagick and CMeDit produced different raw RGBA on {r['file']}")
            join(r["file"],r["sha256"])
            join(("decoder",r["file"]),r["sha256"],r["tools"]["current"]["sha256"])
        groups["raster",n] = [group("raster",r) for r in run["workloads"]]
    audits = {w:audit(root/f"icons-{w}.tsv") for w in (64,256)}
    require(audits[64]["icons"]["hashes"] == audits[256]["icons"]["hashes"], "icon corpus changed")
    require(set(audits[256]) == {"fixtures","wallpapers","icons"} and set(audits[64]) == {"icons"},
            "incomplete audit")
    identity(icons,1)
    icon_render.check(icons,root/"icons-256.tsv")
    require(icons["runs"] == 6 and icons["limit"] is None and len(icons["rows"]) == audits[256]["icons"]["eligible"],
            "incomplete icon survey")
    for k,sha in icons["binaries"].items():
        require(sha == anchor["binaries"][k], "icon renderer changed")
    groups["icons",1] = [group("icons",r) for r in icons["rows"]]
    if live:
        for file,sha in scripts.items():
            paths = [p/file for p in (HERE,HERE.parent,HERE.parent/"codec_bench",ROOT/"examples") if (p/file).is_file()]
            require(len(paths) == 1 and digest(paths[0]) == sha, f"benchmark source changed: {file}")
    earlier = ROOT/"docs/benchmarks/opening"
    change = {size:changes(earlier/f"svg-{old}.tsv",root/f"icons-{size}.tsv")
              for size,old in ((256,"external"),(64,"64"))}
    photos = {}
    for n in (4,1):
        previous = load(earlier/f"rust-file-{n}.json")["cases"]
        for kind,run in (("PNG",png_runs["file",n]), ("JPEG",jpeg_runs[n])):
            photos[kind,n] = photo_matches(previous,run["cases"])
    data.update(groups=groups, diagrams=diagrams, native=libraries, pressure=pressure, retention=retention,
                terminal=terminal_runs,
                links=links, photos=photos,
                icons=icons, audits=audits, change=change, png=png_runs, jpeg=jpeg_runs, raster=raster,
                scripts=scripts)
    return data
