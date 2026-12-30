#!/usr/bin/env python3
"""Recompute the picture tables and the offline explorer from raw, checked trials."""
import argparse
import csv
import hashlib
import io
import json
import os
from pathlib import Path
from statistics import median
import tempfile

from fixtures import HERE, generate
from format_bench import digest
from results import (DEST, DRAWINGS, ENGINES, METRICS, TESTS, UNITS, leader, name, pair,
                     records, render, require, terminal)

ORDER = {
    "svg": ("current", "before", "resvg", "librsvg"),
    "native": ("current", "resvg-51", "resvg"),
    "icons": ("current", "resvg", "librsvg"),
    "kitty": ("current-zlib", "chafa", "timg", "current", "before-zlib", "before"),
    "cells": ("current", "chafa", "timg", "before"),
    "ssh": ("current-zlib", "chafa", "timg", "before-zlib"),
    "limited": ("ssh","ssh-c"),
    "file": ("editor", "image", "png", "cmedit", "native", "png-native"),
    "bytes": ("cmedit", "image", "png", "native", "png-native"),
    "jpeg": ("cmedit", "image", "native"),
    "raster": ("current", "magick", "pngtopnm", "djpeg", "before"),
}
ORDER["ssh-c"] = ORDER["ssh"]
NOTE = {
    "svg":"Includes process launch, reading the file and writing a complete PNG. Both CMeDit builds use the same benchmark adapter.",
    "native":"Starts with SVG bytes in memory. Stops with the parsed scene and pixels live. CMeDit returns straight RGBA and both resvg versions return premultiplied RGBA.",
    "icons":"Each value is a median of per-icon medians. Only unique icons inside both visual limits and free of warnings enter this run.",
    "kitty":"A local 120 × 40 PTY. Ends at a complete graphics frame. CMeDit can use zlib. The raw control withholds negotiation. Viewers can choose different sizes and encodings.",
    "cells":"Launch to the first half-block picture, with no replies to editor probes. Earlier editor warnings from the fitted viewport exclude the same file here.",
    "ssh":"Authenticated OpenSSH over local pipes. Encrypted traffic is paced at 10 Mbit/s with 40 ms round-trip delay. SSH compression is off. Terminal compression is available.",
    "ssh-c":"The same OpenSSH test with SSH compression on. The byte count is terminal output before SSH compression.",
    "limited":"One core shared by editor, OpenSSH and relay. Each editor is limited to 40 MiB of virtual address space. The complete graphic must match the uncapped render. The link runs at 10 Mbit/s with 40 ms round-trip delay.",
    "file":"Warm file to decoded pixels. Read-all includes a separate input buffer. Native layouts can have fewer channels. Timings exclude process launch.",
    "bytes":"Compressed PNG bytes already in memory. The stock and direct decoders also ran with their native channel layouts.",
    "jpeg":"Full JPEG file to pixels, including file read. The first two paths returned identical RGBA. Native layout may require less memory.",
    "raster":"Includes launch, file read and output. CMeDit and ImageMagick write RGBA. The other tools write RGB with a Netpbm header. Only applicable tools are measured.",
}
SHOW = {"native":("parse_ms","raster_ms","heap_mib","live_mib"),"svg":("bytes",),"raster":("bytes",),
        "icons":("bytes",),"file":("heap_mib","live_mib"),"bytes":("heap_mib","live_mib"),
        "jpeg":("heap_mib","live_mib")}
COLS = ("test", "cores", "input", "renderer", "eligible", "runs", "ms", "q1_ms", "q3_ms",
        "cpu_ms", "peak_mib", "parse_ms", "raster_ms", "heap_mib", "live_mib", "bytes",
        "preview_ms", "previews", "preview_bytes", "encoding", "width", "height", "channels", "blocks",
        "lines", "input_sha256")


def ordered(data):
    for test in TESTS:
        for n in (4,1):
            if (test,n) in data["groups"]:
                yield test,n,data["groups"][test,n]


def medians(data):
    result = io.StringIO()
    out = csv.DictWriter(result, fieldnames=COLS, lineterminator="\n", extrasaction="ignore")
    out.writeheader()
    for test,n,rows in ordered(data):
        for row in rows:
            for k in ORDER[test]:
                if k not in row["tools"]:
                    continue
                fields = row["tools"][k]
                width, height = fields.get("size", (None,None))
                line = dict(fields, test=test, cores=n, input=row["id"], renderer=name(test,k),
                            runs=len(fields["trials"]["ms"]),input_sha256=row["sha"],width=width,height=height)
                out.writerow({k:round(v,7) if isinstance(v,float) else v for k,v in line.items()})
    return result.getvalue()


def aggregates(rows, test, predicate=None, label=None):
    group = [x for x in rows if not predicate or predicate(x)]
    assert group
    tools = {}
    for k in ORDER[test]:
        if any(k not in row["tools"] or not row["tools"][k]["eligible"] for row in group):
            continue
        tools[k] = {f:median(row["tools"][k][f] for row in group)
                    for f in (*METRICS, *SHOW.get(test, ("bytes",)))}
        tools[k]["eligible"] = True
    return dict(id="median", label=label or f"{len(group):,} icons", tools=tools, count=len(group))


def overview(rows, test):
    if test == "icons":
        return [aggregates(rows,test)]
    if test in ("file","bytes"):
        return [aggregates(rows,test,lambda r:r["id"].startswith("kodim"),"24 Kodak PNGs")]
    if test == "jpeg":
        return [aggregates(rows,test,lambda r:r["id"].endswith(ending),title)
                for ending,title in [("-base.jpg","24 Kodak baseline"),("-prog.jpg","24 Kodak progressive")]]
    return []


def subgroups(rows, test):
    if test == "limited":
        # This is a pressure check. There are no paired competitors.
        return []
    if test in ("kitty","cells","ssh","ssh-c"):
        return [("SVG", [r for r in rows if r["id"] in terminal.SVG]),
                ("Raster", [r for r in rows if r["id"] in terminal.PHOTOS])]
    if test in ("file","bytes"):
        return [("All",rows), ("Kodak", [r for r in rows if r["id"].startswith("kodim")])]
    return [("All",rows)]


def high_water(session):
    # Some /proc samples taken during a live update show a higher VmHWM
    # than the final snapshot. Keep the largest value actually observed.
    readings = [session["initial"], *(r[k] for r in session["rows"] for k in ("opened", "closed"))]
    return max(max(s[2:]) for s in readings)


def shared_inputs(rows):
    return [r for r in rows if all(r["tools"][k]["eligible"] for k in ("chafa","timg"))]


def shared_viewers(data):
    text = ["## Same set of viewer comparisons", "",
            "Only inputs inside the thumbnail limit against **both** other viewers enter each graphics "
            "row. The cells test uses all visible half-block frames. Counts are CMeDit lower / close / higher. "
            "Speed is the median per-file time ratio. Peak savings is the median of the per-file percentage reductions.", "",
            "| Display | Cores | Inputs | Compared with | Elapsed | CPU | Peak RSS | Speed | Peak savings |",
            "| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: |"]
    for test,n,rows in ordered(data):
        if test not in ("kitty","cells","ssh","ssh-c"):
            continue
        shared = shared_inputs(rows)
        for k in ("chafa","timg"):
            values = [pair(shared,leader(test),k,m) for m in METRICS]
            counts = [f"{s['wins']} / {s['close']} / {s['losses']}" for s in values]
            text.append("| "+" | ".join([TESTS[test],str(n),str(len(shared)),ENGINES[k],*counts,
                        f"{values[0]['ratio']:.2f}×",f"{values[2]['reduction']:.1f}%"])+" |")
    return [*text,""]


def joint_rounds(rows, metric):
    # Separate pair counts cannot establish which individual rounds
    # were lower against *both* programs. Compare the same three launches.
    lower = runs = 0
    for row in rows:
        samples = [row["tools"][k]["trials"][metric] for k in ("current-zlib","chafa","timg")]
        for ours, chafa, timg in zip(*samples, strict=True):
            runs += 1
            lower += ours < min(chafa, timg)
    return lower,runs


def ssh_drawings(data):
    text = ["## Common SVGs over SSH", "",
            "These are the same drawings at both core settings and with SSH compression off and on. "
            "Each viewer cell reports the median across files in ms / CPU ms / peak MiB. The last two "
            "columns count individual paired rounds where CMeDit was strictly lower than **both** viewers.", "",
            "| Cores | SSH compression | CMeDit | Chafa | timg | Faster | Lower peak RSS |",
            "| ---: | --- | ---: | ---: | ---: | ---: | ---: |"]
    selection = None
    wins = less = total = 0
    for n in (4,1):
        for mode in ("ssh","ssh-c"):
            rows = [r for r in shared_inputs(data["groups"][mode,n]) if r["id"] in terminal.SVG]
            labels = [r["label"] for r in rows]
            require(rows and (selection is None or selection == labels), "different shared SVGs over SSH")
            selection = labels
            times = [" / ".join(f"{median(r['tools'][k][m] for r in rows):.2f}" for m in METRICS)
                     for k in ("current-zlib","chafa","timg")]
            earlier, runs = joint_rounds(rows,"ms")
            smaller, peaks = joint_rounds(rows,"peak_mib")
            require(runs == peaks, "missing SSH memory readings")
            wins += earlier
            less += smaller
            total += runs
            text.append("| "+" | ".join([str(n), "On" if mode=="ssh-c" else "Off", *times,
                        f"{earlier} / {runs}", f"{smaller} / {runs}"])+" |")
    return [*text, "", "Inputs include "+", ".join(selection)+".",
            "", f"Across {total} paired rounds, CMeDit delivered the complete frame sooner than both "
            f"viewers in {wins} and used less peak RSS than both in {less}.", ""]


def counts(rows, test):
    result = []
    ours = leader(test)
    for caption,subset in subgroups(rows,test):
        for other in ORDER[test][1:]:
            if not any(other in row["tools"] and row["tools"][other]["eligible"] for row in subset):
                continue
            details = {m:pair(subset,ours,other,m) for m in METRICS}
            result.append((caption,other,details))
    return result


def tables(data):
    text = ["# Complete picture measurements", "",
            "[Findings](README.md) · [Interactive comparison](comparison.html) · [CSV](medians.csv) · [Method](method.md)",
            "", "Each cell gives **elapsed ms / CPU ms / peak resident MiB**. Lower is better. "
            "These are medians for the tested programs on one host. Figures include only the application process. "
            "The [CSV](medians.csv) also lists quartiles, dimensions and every timed icon.",
            "", "The first program in each table is CMeDit. The counts are **lower / close / higher** for it against "
            "the named alternative. Lower or higher requires a reduction of at least 10% relative to the slower or "
            "larger result and a lower value in at least five sixths of paired rounds.",
            "", "**Faster rounds** counts individual paired times, including small differences. Ties do not count "
            "as faster. **Speed** is the median of the alternative’s elapsed time divided by CMeDit’s for each "
            "file. Values above 1 favour CMeDit. **RSS saved** is the median percentage reduction in peak "
            "resident memory relative to the other program. A negative number means CMeDit used more.",
            "", "An asterisk marks a warning, incomplete render or visual disagreement excluded from that comparison. "
            "A dash means the program produced no eligible timing. File medians include all runs. "
            "Group medians treat every file equally. See [the visual checks](#visual-checks).", ""]
    for test,n,rows in ordered(data):
        heading = f"{TESTS[test]} · {n} core"+("s" if n != 1 else "")
        text.extend([f"## {heading}", "", NOTE[test], ""])
        paired = counts(rows,test)
        if paired:
            text.extend(["| Set | Compared with | Elapsed | CPU | Peak RSS | Faster rounds | Speed | RSS saved |",
                         "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |"])
        for caption,k,stat in paired:
            items = [f"{s['wins']} / {s['close']} / {s['losses']}" for s in stat.values()]
            times = stat["ms"]
            text.append("| "+" | ".join([caption,name(test,k),*items,
                        f"{times['lower_trials']:,} / {times['trials']:,}", f"{times['ratio']:.2f}×",
                        f"{stat['peak_mib']['reduction']:.1f}%"])+" |")
        order = ORDER[test]
        if test == "limited":
            text.extend(["Three fresh runs per drawing and setting after preflight. Peaks in the following "
                         "summary are maxima across all individual sessions. Times are medians of file medians.", "",
                         "| SSH compression | Previews / frames | Preview ms | Complete ms | CPU ms | Median peak MiB | Maximum peak MiB |",
                         "| --- | ---: | ---: | ---: | ---: | ---: | ---: |"])
            for k in order:
                values = [r["tools"][k] for r in rows]
                peaks = [x for v in values for x in v["trials"]["peak_mib"]]
                previews = [v["preview_ms"] for v in values if v["preview_ms"] is not None]
                count = sum(v["previews"] for v in values)
                early = f"{median(previews):.2f}" if previews else "—"
                text.append(f"| {'On' if k == 'ssh-c' else 'Off'} | {count} / {len(peaks)} | {early} | "
                            f"{median(v['ms'] for v in values):.2f} | {median(v['cpu_ms'] for v in values):.2f} | "
                            f"{median(v['peak_mib'] for v in values):.2f} | {max(peaks):.2f} |")
        text.extend(["","| Input | "+" | ".join(name(test,k) for k in order)+" |",
                     "| --- |"+" ---: |"*len(order)])
        for row in overview(rows,test)+([] if test=="icons" else rows):
            results = []
            for k in order:
                values = row["tools"].get(k)
                if values is None:
                    results.append("—")
                else:
                    cell = " / ".join(f"{values[m]:.2f}" for m in METRICS)
                    results.append(cell+("" if values["eligible"] else " \\*"))
            text.append("| "+" | ".join([row["label"],*results])+" |")
        text.append("")
        if test in ("ssh","ssh-c"):
            text.extend(["CMeDit cell preview and complete graphics frame. Bytes count terminal output through "
                         "the end of the first graphic, before SSH framing and any stream compression.", "",
                         "| File | Preview ms | Previews / trials | CMeDit KiB | Chafa KiB | timg KiB |",
                         "| --- | ---: | ---: | ---: | ---: | ---: |"])
            for row in rows:
                current = row["tools"]["current-zlib"]
                elapsed = current["preview_ms"]
                text.append("| "+" | ".join([row["label"],f"{elapsed:.2f}" if elapsed is not None else "—",
                    f"{current['previews']} / {len(current['trials']['ms'])}",
                    *(f"{row['tools'][k]['bytes']/1024:.1f}" for k in order[:3])])+" |")
            text.append("")
    text.extend(shared_viewers(data))
    text.extend(ssh_drawings(data))
    text.extend(["## Terminal image sizes and differences", "",
                 "The four-core local PTY used the same 120 × 40 terminal for each program. The pixels sent "
                 "need not cover exactly the same area. The last two columns show the larger percentage of "
                 "visibly different thumbnail pixels on white or black against CMeDit. For graphics comparisons, "
                 "values above 1% exclude that pair from the counts. This screen can miss small details.", "",
                 "| Input | CMeDit | Chafa | timg | Chafa difference | timg difference |",
                 "| --- | ---: | ---: | ---: | ---: | ---: |"])
    for row in data["terminal"][4]["rows"]:
        if row["mode"] != "kitty":
            continue
        sizes = [row["tools"][k]["first"] for k in ("current-zlib","chafa","timg")]
        title = next(x["label"] for x in data["groups"]["kitty",4] if x["id"] == row["id"])
        scores = [max(row["thumbnail"][k][bg] for bg in ("white","black")) for k in ("chafa","timg")]
        text.append("| "+" | ".join([title,*(f"{s['width']} × {s['height']}" for s in sizes),
                                      *(f"{v:.4f}%" for v in scores)])+" |")
    text.extend(["","## Memory limits", "", "All values in MiB. The first column of measurements is the largest peak "
                 "RSS across three fresh processes per drawing at a 40 MiB address-space limit. The continuous "
                 "sessions reopened four drawings in sequence five times, for 20 verified frames per session.", "",
                 "| Cores | Highest fresh RSS | Session limit | Initial RSS | High-water RSS | Last close | Largest virtual size |",
                 "| ---: | ---: | ---: | ---: | ---: | ---: | ---: |"])
    for n,record in data["pressure"].items():
        high = max(v["peak_kib"] for values in record["fresh"].values() for v in values)/1024
        for session in record["cycles"]:
            end = session["rows"][-1]["closed"]
            text.append(f"| {n} | {high:.2f} | {session['limit_mib'] or 'Uncapped'} | "
                        f"{session['initial'][3]/1024:.2f} | {high_water(session)/1024:.2f} | {end[3]/1024:.2f} | {end[0]/1024:.2f} |")
    text.extend(["","Independent longer sessions. Each column after start is resident MiB after the indicated "
                 "number of opens and closes. The pressure test above and this repeat use separate processes.", "",
                 "| Cores | Limit | Start | 20 | 40 | 60 | 80 | 100 | Highest reading |",
                 "| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"])
    for n,record in data["retention"].items():
        for session in record["cycles"]:
            rss = [r["closed"][3] for r in session["rows"][19::20]]
            readings = [session["initial"][3],*rss,high_water(session)]
            text.append(f"| {n} | {session['limit_mib'] or 'Uncapped'} | "+
                        " | ".join(f"{v/1024:.2f}" for v in readings)+" |")
    text.extend(["", "## Repeated photo inputs", "",
                 "Full-size file decodes shared with the [opening study](../opening/README.md). Identical inputs "
                 "have the same file name and SHA-256 digest. Both CMeDit and Rust image must repeat their "
                 "respective RGBA digests to count as unchanged. The timings come from separate runs.", "",
                 "| Format | Cores | Identical inputs | Unchanged pixels |", "| --- | ---: | ---: | ---: |"])
    for (kind,n),(shared,unchanged) in data["photos"].items():
        text.append(f"| {kind} | {n} | {shared} | {unchanged} |")
    text.extend(["", "## Visual checks", "", "Counts are over distinct file contents. The two independent engines are "
                 "resvg 0.45.1 and librsvg 2.60.0. The 1% gate applies separately on black and white. "
                 "Agreement and warning counts can overlap.", "",
                 "| Set | Paths | Unique | Both references ran | Within both | Outside both | References disagree | CMeDit warnings |",
                 "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"])
    for width,report in data["audits"].items():
        for key,stats in report.items():
            label = f"Icons at {width} px" if key=="icons" else key.capitalize()
            text.append("| "+label+" | "+" | ".join(str(stats[k]) for k in
                        ("paths","unique","valid","pass_both","miss_both","different","warn"))+" |")
    text.extend(["", "Changes since the [previous study](../opening/README.md) use the same file digest, "
                 "dimensions and disagreement scores between the two reference CLIs. A gain moves a drawing "
                 "inside both limits. A loss moves it outside one or both. Warnings are counted separately.", "",
                 "| Width | Paired icons | Gains | Losses | Previously warned | Now warned |",
                 "| ---: | ---: | ---: | ---: | ---: | ---: |"])
    for width, change in data["change"].items():
        text.append(f"| {width} | "+" | ".join(str(change[k]) for k in
                    ("count","gain","lost","prior","warnings"))+" |")
    text.extend(["", "Largest fraction of differing pixels across the two backgrounds, in percent. "
                 "The newer resvg control runs directly in Rust. ImageMagick is a separate output audit. "
                 "Its cell gives the worst result against the two reference tools.", "",
                 "| File | vs resvg 0.45.1 | vs librsvg | vs resvg 0.51.0 | Between reference CLIs | ImageMagick |",
                 "| --- | ---: | ---: | ---: | ---: | ---: |"])
    def percent(values):
        return f"{max(values['black'],values['white']):.4f}%" if "black" in values else "size mismatch"
    for cli,libs in zip(data["diagrams"][4]["rows"],data["native"][4]["rows"],strict=True):
        refs = cli["comparisons"]["current"]
        magick = cli.get("magick")
        if not magick:
            result = "—"
        elif "error" in magick:
            result = "error"
        elif any("wrong_size" in v for v in magick.values()):
            result = "size mismatch"
        else:
            worst = max(max(v["black"],v["white"]) for v in magick.values())
            result = f"{worst:.4f}%"
        text.append("| "+" | ".join([cli["label"],percent(refs["resvg"]),percent(refs["librsvg"]),
                    percent(libs["error"]["resvg-51"]),percent(cli["between"]),result])+" |")
    return "\n".join(text)+"\n"


def compact(row):
    values = {}
    for k,metrics in row["tools"].items():
        values[k] = {field:round(value,6) if isinstance(value,float) else value
                     for field,value in metrics.items() if field!="trials" and value is not None}
    return dict(id=row["id"],title=row["label"],tools=values,count=row.get("count"))


def chart_data(data):
    sets = {}
    for test,n,rows in ordered(data):
        group = sets.setdefault(test,dict(label=TESTS[test],note=NOTE[test],
            metrics=[*METRICS,*SHOW.get(test,("bytes",))],order=ORDER[test],ours=leader(test),
            names={k:name(test,k) for k in ORDER[test]},runs={}))
        grouped = overview(rows,test)
        examples = grouped+([] if test=="icons" else rows)
        stats = {}
        peer = {"svg":"resvg","native":"resvg-51","icons":"resvg","kitty":"timg","cells":"timg",
                "ssh":"timg","ssh-c":"timg","limited":"ssh-c","file":"image","bytes":"image","jpeg":"image","raster":"magick"}[test]
        for label,selection in subgroups(rows,test):
            stats[label] = {}
            for other in ORDER[test][1:]:
                # Match the viewer cohorts used in the release text. Individual
                # pair counts (including valid comparisons to only one viewer)
                # remain in the per-program tables.
                shared = test in ("kitty","ssh","ssh-c") and other in ("chafa","timg")
                valid = shared_inputs(selection) if shared else selection
                if not any(other in r["tools"] and r["tools"][other]["eligible"] for r in valid):
                    continue
                stats[label][other] = {}
                fields = (*METRICS,"parse_ms","raster_ms") if test=="native" else METRICS
                for field in fields:
                    item = pair(valid,leader(test),other,field)
                    stats[label][other][field] = dict(
                        counts=[item[k] for k in ("wins","close","losses")],shared=shared,
                        ratio=round(item["ratio"],6), reduction=round(item["reduction"],4),
                        lower=item["lower_trials"], trials=item["trials"])
        group["runs"][n] = dict(cases=[compact(x) for x in examples],stats=stats,peer=peer,
            rounds=len(rows[0]["tools"][leader(test)]["trials"]["ms"]))
    def timeline(record):
        return [dict(limit=g["limit_mib"],initial=g["initial"][3],
                     closed=[r["closed"][3] for r in g["rows"]]) for g in record["cycles"]]
    stress = {}
    for n,record in data["pressure"].items():
        fresh = {DRAWINGS[k]:[f["peak_kib"] for f in trials] for k,trials in record["fresh"].items()}
        stress[n] = dict(fresh=fresh,cycles=timeline(record),long=timeline(data["retention"][n]))
    # Surface the software versions in the standalone chart too.
    drawings = data["diagrams"][4]
    versions = data["terminal"][4]["versions"]
    tools = [versions["current"], "resvg "+drawings["versions"]["resvg"],
             drawings["versions"]["librsvg"], versions["chafa"], versions["timg"].split(" (")[0],
             drawings["versions"]["magick"].split("Version: ")[-1].split(" x86")[0],
             "Rust image 0.25.10", "png 0.18.1", "resvg 0.51.0"]
    about = f"Source {drawings['source'][:12]} · "+ " · ".join(tools)
    return dict(sets=sets,stress=stress,svg=list(terminal.SVG),labels=UNITS,about=about)


def chart(data):
    page = (HERE/"chart.html.in").read_text(encoding="utf-8")
    values = json.dumps(chart_data(data),ensure_ascii=False,separators=(",",":"),allow_nan=False)
    require(page.count("@@RESULTS@@") == 1, "missing data slot")
    return page.replace("@@RESULTS@@",values.replace("<","\\u003c"))


def files(dest, data):
    raw = dest/"raw"
    paths = sorted(p for p in raw.iterdir() if p.name.endswith((".gz",".json",".tsv")))
    manifest = "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  raw/{p.name}\n" for p in paths)
    return {"tables.md":tables(data), "medians.csv":medians(data),
            "comparison.html":chart(data), "inputs.sha256":manifest}


def replay(adapter, drawings):
    """Recheck the actual renderer at each worker count without installing the other CLIs."""
    original = os.sched_getaffinity(0)
    cpus = drawings["cpus"]
    require(set(cpus) <= original, "replay needs the recorded CPU set")
    with tempfile.TemporaryDirectory(prefix="replay-") as home:
        folder = Path(home)/"documents"
        folder.mkdir()
        paths = generate(folder)
        for row in drawings["rows"]:
            require(digest(paths[row["id"]]) == row["sha256"], f"changed input {row['id']}")
        try:
            for n in range(1,len(cpus)+1):
                os.sched_setaffinity(0,cpus[:n])
                for row in drawings["rows"]:
                    source = paths[row["id"]]
                    _, actual = render.execute([adapter,"svg",source.name],folder)
                    expected = row["tools"]["current"]
                    for field in ("size","sha256","rgba_sha256"):
                        require(actual[field] == expected[field], f"{n} cores, {row['id']} changed {field}")
                print(f"Matched {len(paths)} PNG files and rasters on CPUs {cpus[:n]}")
        finally:
            os.sched_setaffinity(0,original)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--directory",type=Path,default=DEST,help="contains raw/ from suite.py")
    cli.add_argument("--check",action="store_true",help="read only and fail on any stale table or chart")
    cli.add_argument("--live",action="store_true",help="also require the recorded source and script hashes")
    cli.add_argument("--replay",type=Path,metavar="FORMAT_IO",help="compare fresh SVG exports on one to four cores")
    args=cli.parse_args()
    data=records(args.directory/"raw",args.live)
    if args.replay:
        replay(args.replay.resolve(),data["diagrams"][4])
    for filename, text in files(args.directory,data).items():
        path = args.directory/filename
        if args.check:
            require(path.read_bytes() == text.encode(), f"stale results in {filename}")
            print("Verified",path)
        else:
            path.write_text(text,encoding="utf-8",newline="")
            print("Wrote",path)


if __name__ == "__main__":
    main()
