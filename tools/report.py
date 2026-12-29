"""Generate a stand-alone, offline benchmark viewer from the paired runs."""
import argparse
import json
from pathlib import Path

from check_benchmarks import (check, folder_results, page_results, previous_results,
                              previous_table, reader_results, wide_results, workbook_results)
from picture_memory import peak_rows


def measurements(root):
    """Keep workloads together and use only samples from matching binaries."""
    groups = []
    text = json.loads((root / "compare.json").read_text())
    table = json.loads((root / "table-bench.json").read_text())
    check(root)
    earlier = previous_results(root)
    past_csv = previous_table(root, earlier)

    def pairs(row, keys, other="Haskell"):
        return [[row["Rust"][key], row[other][key]] for key in keys]

    def group(name, metrics, rows, note, *, previous=None, previous_note=None, other="Haskell"):
        groups.append(dict(name=name, metrics=metrics, rows=rows, note=note, previous=previous,
                           previousNote=previous_note, other=other))

    labels = {"small.txt": "Small text", "source.js": "JavaScript", "wide.js": "Wide JS",
              "large.txt": "1 MiB text", "eight-mib.log": "8 MiB log", "table": "32 MiB CSV"}
    rows, previous = [], []
    for name, item in [*text["workloads"].items(), ("table", table)]:
        prefix = "last" if name == "table" else "type"
        keys = ["open_rss_mib", "open_ms", f"{prefix}_p50_ms", f"{prefix}_p95_ms", "save_ms", "peak_rss_mib"]
        rows.append([labels[name], pairs(item["medians"], keys)])
        if earlier:
            past = past_csv if name == "table" else earlier["workloads"][name]
            if past:
                previous.append([labels[name], pairs(past["medians"], keys, "Previous")])
    past_note = ""
    if earlier:
        past_note = (f'Medians of {earlier["runs"]} pairs per text file against the earlier Rust release. '
                     f'Each run has {earlier["keys_per_run"]} individually rendered keys.')
        if past_csv:
            past_note += f' CSV uses {past_csv["runs"]} separate pairs and reports the last editable cell.'
    group("Editing", [
        ("Open RSS", "Resident memory after opening (MiB)"),
        ("Open time", "Time to first usable frame (ms)"),
        ("Typing p50", "Median key-to-frame latency (ms)", 4),
        ("Typing p95", "95th percentile key-to-frame latency (ms)", 4),
        ("Save", "Time to save confirmation (ms)"),
        ("Peak RSS", "Peak resident memory through save (MiB)"),
    ], rows, f'Medians of {text["runs"]} paired runs per text file and {table["runs"]} for CSV in a 120 × 40 Linux PTY. '
             f'Each text run has {text["keys_per_run"]} keys. CSV shows the last editable cell.',
          previous=previous, previous_note=past_note)

    folder = folder_results(root)
    if folder:
        info, results = folder
        keys = ("open_ms", "resident_mib", "key_ms", "p95_ms", "peak_mib", "bytes_per_key")
        labels = {"cells": "Cell UI", "graphics": "Full graphics"}
        values = [[labels[m], pairs(row, keys)] for m, row in results.items()]
        old = []
        if "Previous Rust" in info["binaries"]:
            old = [[labels[m], pairs(row, keys, "Previous Rust")] for m, row in results.items()]
        group("Folders", [
            ("Open time", "First folder grid (ms)"), ("RSS", "Resident memory after navigation (MiB)"),
            ("Move p50", "Median selection change (ms)", 4), ("Move p95", "95th percentile selection change (ms)", 4),
            ("Peak RSS", "Peak memory while navigating (MiB)"), ("Traffic", "Median bytes per selection change", 1),
        ], values, f'{info["runs"]} runs with {info["directories"]} folders. Both modes show icons. '
                   f'Timing covers {info["keys"]} moves per run after {info["warmup"]} warm-up keys. '
                   'The PTY acknowledges Kitty graphics and compression. Terminal painting is excluded.', previous=old)

    reader = reader_results(root)
    if reader:
        keys = ("open_ms", "open_mib", "page_p50_ms", "page_p95_ms", "resize_ms", "peak_mib")
        resize = reader_results(root, previous=True)

        def reader_rows(data, other):
            return [[Path(name).suffix[1:].upper(), pairs(item["medians"], keys, other)]
                    for name, item in data["workloads"].items()]

        def reader_note(data):
            return (f'Medians of {data["runs"]} pairs with {data["paragraphs"]:,} paragraphs per document. '
                    f'The test verifies each text export and measures {data["page_keys"]} Page Down keys '
                    'and a resize in a Linux PTY with no graphics replies.')

        group("Reading", [
            ("Open time", "Formatted text · first page (ms)"), ("Open RSS", "Resident memory at open (MiB)"),
            ("Page p50", "Median Page Down latency (ms)", 4), ("Page p95", "95th percentile Page Down latency (ms)", 4),
            ("Reflow", "Resize from 120 to 80 columns (ms)"), ("Peak RSS", "Peak resident memory (MiB)"),
        ], reader_rows(reader, "Haskell"), reader_note(reader),
              previous=reader_rows(resize, "Previous") if resize else None,
              previous_note="Using the earlier build from the resize experiment. " + reader_note(resize) if resize else None)

    if (root / "page-bench.json").exists():
        doc = json.loads((root / "page-bench.json").read_text())
        keys = ("open_ms", "open_rss_mib", "peak_rss_mib")
        values = [[Path(name).suffix[1:].upper(), pairs(row, keys)] for name, row, _ in page_results(root)]
        group("Pages", [
            ("First image", "First complete Kitty image (ms)"), ("Open RSS", "Resident memory at first image (MiB)"),
            ("Peak RSS", "Peak memory through 500 ms after display (MiB)"),
        ], values, f'Medians of {doc["runs"]} paired runs in 120 × 40 PTYs with 8 × 16 px cells and matching image dimensions. '
                   'Includes the complete RGBA transfer. Terminal painting is excluded.')

    images = peak_rows(root / "image-memory.log", text["binaries"])
    if images:
        group("Pictures", [("Peak RSS", "Picture editing · peak resident memory (MiB)")],
              [[name, [value]] for name, value in images], "One run per editor on a 1,280 × 1,014 JPEG. "
              "The crop ran separately. The other peaks are cumulative across 20 heals, a 50% resize and undo.")

    sheet = workbook_results(root)
    if sheet:
        info, totals = sheet
        group("Workbook", [("XLSX to CSV", "Workbook conversion (ms)"), ("Peak RSS", "Peak memory during conversion (MiB)")],
              [[f'{info["rows"]:,} rows', pairs(totals, ("elapsed_ms", "peak_mib"))]],
              f'Medians of {info["runs"]} pairs after warm-up, including startup. Both programs evaluated '
              f'{info["formulas"]:,} uncached formulas. All {info["csv_bytes"]:,} output bytes matched the expected CSV.')

    if (root / "codec-bench.json").exists():
        from check_codecs import results
        saved, series = results(root)
        if saved["platform"] == text["platform"] and all(
                text["binaries"][lang]["commit"] == commit for lang, commit in saved["commits"].items()):
            formats = {}
            for fmt, name, values in series:
                formats.setdefault(fmt, []).append([name, values])
            group("Decoding", [("Decode time", "Image decode time (ms)"), ("Peak RSS", "Peak decoder memory (MiB)")],
                  formats, f'Medians of {saved["runs"]} paired runs in fresh processes. Timing excludes file reads and '
                           'pixel hashing. Peak memory includes the input. All frame hashes match.')

    wide = wide_results(root, text, "Haskell")
    old_wide = wide_results(root, earlier, "Previous")
    if wide or old_wide:
        keys = ("move_p50_ms", "edit_p50_ms", "cancel_ms", "undo_ms", "redo_ms", "save_ms")
        actions = ("Move", "Type", "Cancel", "Undo", "Redo", "Save")

        def wide_rows(data, other):
            return [[name, [v]] for name, v in zip(actions, pairs(data["medians"], keys, other), strict=True)]

        def wide_note(data):
            return (f'Medians of {data["runs"]} pairs. The 8 MiB field includes escaped quotes, wide characters and a newline. '
                    'Move and Type use within-run medians. Cancel includes the Escape timeout.')

        old = wide_rows(old_wide, "Previous") if old_wide else None
        group("Wide CSV", [("Latency", "Editing next to an 8 MiB quoted cell (ms)", 4)],
              wide_rows(wide, "Haskell") if wide else old, wide_note(wide or old_wide),
              previous=old if wide else None, previous_note=wide_note(old_wide) if old_wide else None,
              other="Haskell" if wide else "Earlier Rust")

    return groups


template = r'''<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CMeDit benchmark comparison</title>
<style>
:root{--rust:var(--chart-1,#087e82);--hs:var(--chart-3,#ac5c2d);--ink:var(--foreground,#202d3c);--quiet:var(--muted-foreground,#52647a);--divider:var(--border,#d6dee6)}
*{box-sizing:border-box}
html,body{margin:0;padding:0;color:var(--ink);font:14px/1.43 var(--font-sans,system-ui,sans-serif)}
main{max-width:810px;margin:auto}
header,.legend,.line{display:flex;align-items:center}
header{justify-content:space-between;flex-wrap:wrap;gap:8px;margin-top:12px}
.legend{font-weight:600;gap:15px}
i{display:inline-block;width:10px;height:10px;background:var(--rust);border-radius:2px;margin-right:5px}
.hs{background:var(--hs)}
nav{display:grid;width:100%;grid-template-columns:repeat(auto-fit,minmax(103px,1fr));gap:4px}
#groups{grid-template-columns:repeat(auto-fit,minmax(82px,1fr));gap:0;border-bottom:1px solid var(--divider)}
#groups button{border:none;border-radius:0;padding:9px 2px;border-bottom:2px solid transparent;font-size:13px;color:var(--quiet);background:none}
#groups button[aria-pressed=true]{border-color:var(--rust);font-weight:650;color:var(--ink)}
#metrics{margin-top:10px}
#compare{font-size:12px;color:var(--quiet)}
select:focus-visible,button:focus-visible{outline:2px solid var(--ring,var(--rust));outline-offset:1px}
button:hover{background:var(--secondary,#e6f0f5)}
select{background:var(--background,#fff);color:inherit;border:1px solid var(--divider);border-radius:var(--radius,5px);font:inherit;padding:4px}
[hidden]{display:none!important}
button{font:inherit;font-size:12px;font-weight:500;cursor:pointer;padding:5px 2px;border:1px solid var(--divider);background:transparent;color:inherit;border-radius:var(--radius,5px)}
button[aria-pressed=true]{background:var(--secondary,#e6f0f5);color:var(--secondary-foreground,#142936);border-color:var(--rust)}
h2{font-size:16px;margin:0}
.controls{display:flex;align-items:center;justify-content:space-between;gap:6px;flex-wrap:wrap;margin:14px 0 8px}
.controls label{display:flex;align-items:center;font-size:12px;gap:4px;cursor:pointer}
section{display:grid;grid-template-columns:98px minmax(0,1fr);align-items:center;padding:9px 0;border-top:1px solid var(--divider)}
section strong{font-size:13px;font-weight:550}
section strong span{display:block;font-size:11px;font-weight:450;color:var(--quiet);font-variant-numeric:tabular-nums}
.line{gap:8px;font:12px var(--font-mono,monospace);font-variant-numeric:tabular-nums;margin:2px 0;min-height:16px}
.line span{flex:1;display:block}
.line b{display:block;height:11px;border-radius:0 2px 2px 0;min-width:1px}
.line output{width:72px;text-align:right}
.rust{background:var(--rust)}
small{display:block;font-size:12px;line-height:1.5;color:var(--quiet);margin-top:6px}
@media(max-width:680px){header{gap:6px}nav{grid-template-columns:repeat(3,minmax(0,1fr))}#groups{grid-template-columns:repeat(4,minmax(0,1fr))}#groups button{font-size:12px;padding:6px 1px}section{grid-template-columns:88px minmax(0,1fr)}.line output{width:61px}button{padding:4px 1px}}
</style>
</head>
<body>
<main>
<nav id="groups" aria-label="Workload"></nav>
<nav id="metrics" aria-label="Measurement"></nav>
<header><div class="legend"><span><i></i>Rust</span><span><i class="hs"></i><span id="other">Haskell</span></span></div>
<label id="compare" hidden>Compare with <select id="baseline"><option>Haskell</option><option>Earlier Rust</option></select></label>
</header>
<div class="controls"><h2></h2><select id="format" aria-label="Image format" hidden></select><label><input type="checkbox" id="relative" checked>Scale each pair separately</label></div>
<div id="bars" aria-live="polite"></div>
<small id="notes"></small>
</main>
<script>
const groups=__GROUPS__;
const groupNav=document.querySelector("#groups");
const metricNav=document.querySelector("#metrics");
const baseline=document.querySelector("#baseline");
const compare=document.querySelector("#compare");
const relative=document.querySelector("#relative");
const format=document.querySelector("#format");
let active=0, metric=0;
function button(parent,name,title,action){
  const b=document.createElement("button");
  b.textContent=name;
  b.title=title;
  b.addEventListener("click",action);
  parent.append(b);
}
function press(nav,index){
  Array.from(nav.children).forEach((b,j)=>b.setAttribute("aria-pressed",j===index));
}
function choose(index){
  active=index;
  metric=0;
  press(groupNav,index);
  const group=groups[index];
  metricNav.replaceChildren();
  group.metrics.forEach(([name,title],i)=>button(metricNav,name,title,()=>{metric=i;show();}));
  metricNav.hidden=group.metrics.length<2;
  compare.hidden=!group.previous?.length;
  if(compare.hidden)baseline.selectedIndex=0;
  format.hidden=Array.isArray(group.rows);
  format.replaceChildren();
  if(!format.hidden)for(const name of Object.keys(group.rows))format.add(new Option(name,name));
  show();
}
function show(){
  press(metricNav,metric);
  const group=groups[active];
  const [,title,digits=2]=group.metrics[metric];
  document.querySelector("h2").textContent=title;
  const historical=!compare.hidden && baseline.selectedIndex===1;
  const other=historical ? "Earlier Rust" : group.other;
  document.querySelector("#other").textContent=other;
  const rows=historical ? group.previous : format.hidden ? group.rows : group.rows[format.value];
  const data=rows.map(([name,values])=>[name,values[metric]]);

  const peak=Math.max(...data.flatMap(r=>r[1]));
  const graph=document.getElementById("bars");
  graph.replaceChildren();
  for(const [name,values] of data){
    const max=relative.checked ? Math.max(...values) : peak;
    const group=document.createElement("section");
    const title=document.createElement("strong");
    title.textContent=name;
    const change=document.createElement("span");
    const delta=100*(values[0]/values[1]-1);
    const label=Math.abs(delta)<0.05?"Even":delta < -99.9?">99.9% lower":
      Math.abs(delta).toFixed(1)+"% "+(delta<0?"lower":"higher");
    change.textContent=label;
    change.title="Rust relative to "+other;
    change.setAttribute("aria-label","Rust compared with "+other+" is "+label);
    title.append(change);
    const pair=document.createElement("div");
    for(const [j,v] of values.entries()){
      const line=document.createElement("div");
      line.className="line";
      const rail=document.createElement("span");
      const bar=document.createElement("b");
      bar.className=j===0?"rust":"hs";
      bar.style.width=(100*v/max)+"%";
      rail.append(bar);
      const amount=document.createElement("output");
      amount.textContent=v.toFixed(digits);
      line.setAttribute("aria-label",name+" "+(j===0?"Rust":other)+" "+v);
      line.append(rail,amount);
      pair.append(line);
    }
    group.append(title,pair);
    graph.append(group);
  }
  const note=historical && group.previousNote ? group.previousNote : group.note;
  document.querySelector("#notes").textContent=note+" Lower is better. Percentages compare Rust with "+other+".";
}
groups.forEach(({name},i)=>button(groupNav,name,name,()=>choose(i)));
baseline.onchange=relative.onchange=format.onchange=show;
choose(0);
</script>
</body>
</html>
'''


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path, default=Path("target"))
    parser.add_argument("--check", action="store_true", help="verify the existing report without writing it")
    opts = parser.parse_args()
    path = opts.directory / "comparison.html"
    data = json.dumps(measurements(opts.directory), separators=(",", ":"), allow_nan=False)
    html = template.replace("__GROUPS__", data.replace("<", r"\u003c"))
    if opts.check:
        if not path.is_file() or path.read_text(encoding="utf-8") != html:
            raise SystemExit(f"{path} is missing or out of date")
        print(f"{path} matches the recorded samples")
    else:
        path.write_text(html, encoding="utf-8")
