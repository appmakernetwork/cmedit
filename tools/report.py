"""Generate a stand-alone, offline benchmark viewer from the paired runs."""
from pathlib import Path
import json
import sys
from picture_memory import peak_rows
from check_benchmarks import page_results, previous_results, reader_results, workbook_results

root=Path(sys.argv[1]) if len(sys.argv)>1 else Path("target")
text=json.loads((root/"compare.json").read_text())
table=json.loads((root/"table-bench.json").read_text())
assert text["binaries"]==table["binaries"]
assert text["platform"]==table["platform"]
labels={
    "small.txt":"Small text",
    "source.js":"JavaScript",
    "wide.js":"Wide JS",
    "large.txt":"1 MiB text",
    "eight-mib.log":"8 MiB log",
    "table":"32 MiB CSV",
}
images=peak_rows(root/"image-memory.log",text["binaries"])
workbook = None
sheet = workbook_results(root)
if sheet:
    info, totals = sheet
    workbook = dict(
        rows=info["rows"], runs=info["runs"], formulas=info["formulas"], size=info["csv_bytes"],
        values=[[totals["Rust"][k], totals["Haskell"][k]] for k in ("elapsed_ms", "peak_mib")],
    )
pages=[]
page_runs=0
if (root/"page-bench.json").exists():
    doc=json.loads((root/"page-bench.json").read_text())
    page_runs=doc["runs"]
    for name,row,(w,h) in page_results(root):
        title={"svg":"SVG","pdf":"PDF","docx":"DOCX"}[Path(name).suffix[1:]]
        pages.append([title,[[row["Rust"][k],row["Haskell"][k]] for k in ("open_ms","open_rss_mib","peak_rss_mib")]])
reading = None
reader = reader_results(root)
if reader:
    values = []
    for name, item in reader["workloads"].items():
        medians = item["medians"]
        keys = ("open_ms", "open_mib", "page_p50_ms", "page_p95_ms", "resize_ms", "peak_mib")
        values.append([Path(name).suffix[1:].upper(), [[medians[lang][key] for lang in ("Rust", "Haskell")] for key in keys]])
    reading = dict(runs=reader["runs"], paragraphs=reader["paragraphs"], keys=reader["page_keys"], values=values)
codecs=[]
codec_runs=0
if (root/"codec-bench.json").exists():
    from check_codecs import results
    saved,series=results(root)
    if saved["platform"]==text["platform"] and all(
        text["binaries"][lang]["commit"]==commit for lang,commit in saved["commits"].items()
    ):
        codecs=series
        codec_runs=saved["runs"]
rows=[]
earlier = previous_results(root)
previous = []
for name,item in [*text["workloads"].items(),("table",table)]:
    data=item["medians"]
    keys=["open_rss_mib","open_ms","type_p50_ms","type_p95_ms","save_ms","peak_rss_mib"]
    if name=="table":
        keys[2:4]=["last_p50_ms","last_p95_ms"]
    rows.append([labels[name],[[data["Rust"][k],data["Haskell"][k]] for k in keys]])
    if earlier and name != "table":
        samples = earlier["workloads"][name]["medians"]
        previous.append([labels[name], [[samples["Rust"][k],samples["Previous"][k]] for k in keys]])

template=r'''<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CMeDit benchmark comparison</title>
<style>
:root{--rust:var(--chart-1,#087e82);--hs:var(--chart-3,#ac5c2d);--ink:var(--foreground,#202d3c);--quiet:var(--muted-foreground,#52647a);--divider:var(--border,#d6dee6)}
*{box-sizing:border-box}
html,body{margin:0;padding:0;color:var(--ink);font:14px/1.43 var(--font-sans,system-ui,sans-serif)}
main{max-width:810px;margin:auto}
header,nav,.legend,.line{display:flex;align-items:center}
header{justify-content:space-between;flex-wrap:wrap;gap:8px}
.legend{font-weight:600;gap:15px}
i{display:inline-block;width:10px;height:10px;background:var(--rust);border-radius:2px;margin-right:5px}
.hs{background:var(--hs)}
nav{display:grid;width:100%;grid-template-columns:repeat(6,minmax(0,1fr));gap:4px}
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
@media(max-width:560px){header{display:block}nav{margin-top:8px;grid-template-columns:repeat(3,minmax(0,1fr))}section{grid-template-columns:88px minmax(0,1fr)}.line output{width:61px}button{padding:4px 1px}}
</style>
</head>
<body>
<main>
<header><div class="legend"><span><i></i>Rust</span><span><i class="hs"></i><span id="other">Haskell</span></span></div>
<label id="compare" hidden>Compare with <select id="baseline"><option>Haskell</option><option>Earlier Rust</option></select></label>
<nav aria-label="Measurement"></nav></header>
<div class="controls"><h2></h2><select aria-label="Image format" hidden></select><label><input type="checkbox" id="relative" checked>Scale each pair separately</label></div>
<div id="bars" aria-live="polite"></div>
<small id="notes"></small>
</main>
<script>
const rows=__DATA__;
const images=__IMAGES__;
const workbook=__WORKBOOK__;
const previous=__PREVIOUS__;
const pages=__PAGES__;
const reading=__READING__;
const codecs=__CODECS__;
const metrics=[
  ["Open RSS","Resident memory after opening (MiB)"],
  ["Open","Time to first usable frame (ms)"],
  ["Typing p50","Median key-to-frame latency (ms)"],
  ["Typing p95","95th percentile key-to-frame latency (ms)"],
  ["Save","Time to save confirmation (ms)"],
  ["Peak RSS","Peak resident memory through save (MiB)"]
];
if(images.length)metrics.push(["Pictures","Picture editing · peak resident memory (MiB)"]);
const pageStart=metrics.length;
if(pages.length)metrics.push(["Page load","First complete Kitty image (ms)"],["Page RSS","Resident memory at first image (MiB)"],["Page peak","Peak resident memory through 500 ms after display (MiB)"]);
const sheetStart=metrics.length;
if(workbook)metrics.push(["XLSX to CSV","Complete workbook conversion (ms)"],["XLSX peak","Peak memory during conversion (MiB)"]);
const readerStart=metrics.length;
if(reading) metrics.push(["Reader open","Formatted text · first page (ms)"],["Reader RSS","Formatted text · resident memory at open (MiB)"],
  ["Page Down p50","Formatted text · median Page Down latency (ms)"],["Page Down p95","Formatted text · 95th percentile Page Down latency (ms)"],
  ["Reflow","Resize from 120 to 80 columns (ms)"],["Reader peak","Formatted text · peak resident memory (MiB)"]);
const codecStart=metrics.length;
if(codecs.length)metrics.push(["Decode","Image decode time (ms)"],["Decode RSS","Peak decoder memory (MiB)"]);
const format=document.querySelector(".controls select");
const baseline=document.querySelector("#baseline");
baseline.onchange=()=>show(active);
for(const group of new Set(codecs.map(c=>c[0])))format.add(new Option(group,group));
format.onchange=()=>show(active);
const nav=document.querySelector("nav");
let active=0;
const relative=document.querySelector("#relative");
relative.onchange=()=>show(active);
function show(i){
  active=i;
  Array.from(nav.children).forEach((b,j)=>b.setAttribute("aria-pressed",i===j));
  document.querySelector("h2").textContent=metrics[i][1];
  const codec=i>=codecStart;
  format.hidden=!codec;
  const reader=i>=readerStart && !codec;
  const sheet=i>=sheetStart && i<readerStart;
  const page=i>=pageStart && i<sheetStart;
  const compare=document.querySelector("#compare");
  compare.hidden=i>=6 || !previous.length;
  const historical=!compare.hidden && baseline.selectedIndex===1;
  const other=historical ? "Earlier Rust" : "Haskell";
  document.querySelector("#other").textContent=other;
  const data=codec ? codecs.filter(r=>r[0]===format.value).map(([,name,values])=>[name,values[i-codecStart]]) :
    reader ? reading.values.map(([name,values])=>[name,values[i-readerStart]]) :
    sheet ? [[workbook.rows.toLocaleString("en-US")+" rows",workbook.values[i-sheetStart]]] :
    page ? pages.map(([name,values])=>[name,values[i-pageStart]]) :
    i===6 ? images : (historical ? previous : rows).map(([name,values])=>[name,values[i]]);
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
    const label=Math.abs(delta)<0.05?"Even":Math.abs(delta).toFixed(1)+"% "+(delta<0?"lower":"higher");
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
      amount.textContent=v.toFixed(i===2||i===3||reader && [2,3].includes(i-readerStart)?4:2);
      line.setAttribute("aria-label",name+" "+(j===0?"Rust":other)+" "+v);
      line.append(rail,amount);
      pair.append(line);
    }
    group.append(title,pair);
    graph.append(group);
  }
  const notes=document.querySelector("#notes");
  notes.textContent=codec ? "Medians of __CODEC_RUNS__ paired runs in fresh processes. Timing excludes file reads and pixel hashing. Peak memory includes the input. All frame hashes match." :
    reader ? "Medians of "+reading.runs+" paired runs. Each document has "+reading.paragraphs.toLocaleString("en-US")+" paragraphs. The test checks the text export, then times "+reading.keys+" Page Down keys and a resize in a Linux PTY with no graphics replies." :
    sheet ? "Medians of "+workbook.runs+" paired runs after warm-up, including process startup. Both programs evaluated "+workbook.formulas.toLocaleString("en-US")+" uncached formulas. All "+workbook.size.toLocaleString("en-US")+" output bytes matched the expected CSV." :
    historical ? "Medians of __EARLIER_RUNS__ paired runs against the earlier Rust release. Each text run has __EARLIER_KEYS__ keys. This comparison uses a separate set of samples." :
    page ? "Medians of __PAGE_RUNS__ paired runs. Identical 120 × 40 PTYs, 8 × 16 px cells and matching image dimensions. Includes transfer of the complete RGBA payload. Terminal paint time is excluded." :
    i===6 ? "One run per editor on the same 1280 × 1014 JPEG. The crop session is separate. The other rows are cumulative peaks in a second session with twenty heals, a 50% resize and undo." : "Lower is better. Medians of __TEXT_RUNS__ paired runs per text workload and __CSV_RUNS__ for CSV in a 120 × 40 Linux PTY."+
    ((i===2||i===3)?" CSV uses the final cell. Each text run has __KEYS__ keys and each CSV cell has 25.":"");
  notes.textContent+=" Percentages compare Rust with "+(historical ? "the earlier Rust release." : "Haskell.");
}
metrics.forEach(([name,label],i)=>{
  const b=document.createElement("button");
  b.type="button";b.textContent=name;b.title=label;
  b.addEventListener("click",()=>show(i));nav.append(b);
});
show(codecs.length && !reading ? codecStart : 0);
</script>
</body>
</html>
'''
template=template.replace("__CODECS__",json.dumps(codecs,separators=(",",":"))).replace("__CODEC_RUNS__",str(codec_runs))
template=template.replace("__PAGES__",json.dumps(pages,separators=(",",":"))).replace("__PAGE_RUNS__",str(page_runs))
template=template.replace("__READING__",json.dumps(reading,separators=(",",":")))
template=template.replace("__IMAGES__",json.dumps(images,separators=(",",":")))
template=template.replace("__WORKBOOK__",json.dumps(workbook,separators=(",",":")))
template=template.replace("__PREVIOUS__",json.dumps(previous,separators=(",",":")))
template=template.replace("__EARLIER_RUNS__",str(earlier["runs"] if earlier else 0))
template=template.replace("__EARLIER_KEYS__",str(earlier["keys_per_run"] if earlier else 0))
template=template.replace("__DATA__",json.dumps(rows,separators=(",",":")))
template=template.replace("__TEXT_RUNS__",str(text["runs"])).replace("__CSV_RUNS__",str(table["runs"]))
template=template.replace("__KEYS__",str(text["keys_per_run"]))
(root/"comparison.html").write_text(template)
