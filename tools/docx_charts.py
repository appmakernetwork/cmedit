"""Vary only the embedded DrawingML chart on the original Word pages.

The surrounding paragraphs must have identical geometry and copy results.
Count pixels over the normal colour tolerance in the chart area itself,
so blank paper around a chart cannot conceal a missing label or series.
"""
import argparse
import csv
from pathlib import Path
import re
import subprocess
import zipfile

import numpy as np
from PIL import Image

import docx_parity as docx

ROOT = docx.root / "charts"
PART = "word/charts/chart1.xml"


def xml(kind):
    with zipfile.ZipFile(docx.fixtures / f"t25_chart_{kind}.docx") as z:
        return z.read(PART).decode()


def change(source, *changes):
    for before, after in changes:
        if before not in source:
            raise AssertionError(f"chart fixture changed, missing {before!r}")
        source = source.replace(before, after)
    return source


def variants():
    line, bar, pie = map(xml, ("line", "bar", "pie"))
    for kind, source in zip(("line", "bar", "pie"), (line, bar, pie)):
        yield kind, kind, source
    for pos in ("t", "l", "r", "tr"):
        yield "line", "legend-" + pos, change(line, ('legendPos val="b"', f'legendPos val="{pos}"'))
    yield "bar", "legend-hidden-entry", change(bar, ("</c:legend>",
        '<c:legendEntry><c:idx val="0"/><c:delete val="1"/></c:legendEntry></c:legend>'))
    for a, b in (("auto", "none"), ("diamond", "triangle"), ("star", "dash"), ("dot", "plus"), ("x", "square")):
        yield "line", f"marks-{a}-{b}", change(line, ('symbol val="circle"', f'symbol val="{a}"'),
            ('symbol val="square"', f'symbol val="{b}"'), ('size val="6"', 'size val="10"'))
    yield "line", "smooth", change(line, ("</c:ser>", '<c:smooth val="1"/></c:ser>'))
    gap = change(line, ('<c:pt idx="1"><c:v>42</c:v></c:pt>', ''))
    for blank in ("span", "gap", "zero"):
        yield "line", "blanks-" + blank, change(gap, ("</c:chart>", f'<c:dispBlanksAs val="{blank}"/></c:chart>'))
    yield "line", "narrow", re.sub(r'<c:v>(\d+)</c:v>', lambda m: f"<c:v>{int(m[1])+1000}</c:v>", line)
    yield "line", "ticks", change(line, ('<c:majorGridlines/>',
        '<c:majorGridlines/><c:minorGridlines/><c:majorTickMark val="cross"/>'
        '<c:minorTickMark val="in"/><c:majorUnit val="20"/><c:minorUnit val="5"/>'),
        ('<c:catAx>', '<c:catAx><c:majorTickMark val="none"/><c:tickLblSkip val="2"/>'))
    yield "line", "log", change(line, ('<c:axId val="1002"/><c:scaling>',
        '<c:axId val="1002"/><c:scaling><c:logBase val="10"/>'))
    yield "line", "format", change(line, ('formatCode="General" sourceLinked="1"',
        'formatCode="$0.00" sourceLinked="0"'))
    yield "line", "axis-titles", change(line, *[
        (f"</c:{kind}Ax>", f'<c:title><c:tx><c:rich><a:p><a:r><a:t>{title}</a:t></a:r></a:p>'
         f'</c:rich></c:tx></c:title></c:{kind}Ax>') for kind, title in (("cat", "Quarter"), ("val", "Units"))])
    yield "line", "point-labels", change(line, ("</c:lineChart>",
        '<c:dLbls><c:showVal val="1"/><c:dLblPos val="t"/></c:dLbls></c:lineChart>'))
    yield "bar", "column-labels", change(bar, ("</c:barChart>",
        '<c:dLbls><c:showVal val="1"/><c:dLblPos val="inEnd"/></c:dLbls></c:barChart>'))
    yield "bar", "horizontal", change(bar, ('barDir val="col"', 'barDir val="bar"'),
        ('<c:axPos val="b"/>', '<c:axPos val="tmp"/>'), ('<c:axPos val="l"/>','<c:axPos val="b"/>'),
        ('<c:axPos val="tmp"/>','<c:axPos val="l"/>'))
    yield "bar", "negative", change(bar, ("<c:v>30<","<c:v>-30<"), ("<c:v>58<","<c:v>-58<"))
    yield "bar", "overlap", change(bar, ("<c:barChart>",
        '<c:barChart><c:overlap val="35"/><c:gapWidth val="35"/>'))
    for group in ("stacked", "percentStacked"):
        yield "bar", group, change(bar, ('grouping val="clustered"', f'grouping val="{group}"'))
    yield "bar", "area", change(bar, ("barChart","areaChart"), ('<c:barDir val="col"/>', ''),
        ('grouping val="clustered"','grouping val="standard"'))
    yield "pie", "doughnut", change(pie, ("pieChart","doughnutChart"), ("<c:doughnutChart>",
        '<c:doughnutChart><c:holeSize val="60"/><c:firstSliceAng val="40"/>'))
    yield "pie", "explode", change(pie, ("<c:dLbls>",
        '<c:dPt><c:idx val="2"/><c:explosion val="30"/></c:dPt><c:dLbls>'))
    yield "pie", "percent", change(pie, ("<c:dLbls>",
        '<c:dLbls><c:dLblPos val="outEnd"/><c:showPercent val="1"/><c:separator> / </c:separator>'),
        ('<c:showVal val="1"/>', '<c:showVal val="0"/>'))
    yield "pie", "hidden-label", change(pie, ("<c:dLbls>",
        '<c:dLbls><c:dLbl><c:idx val="1"/><c:delete val="1"/></c:dLbl>'))
    yield "pie", "single", re.sub(r"<c:v>(42|35|58)</c:v>", "<c:v>0</c:v>", pie)
    # Use two different x ranges so independently rescaling each line
    # would put the two series at the wrong horizontal positions.
    def numbers(tag, values):
        points = "".join(f'<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>' for i, v in enumerate(values))
        return f'<c:{tag}><c:numLit><c:ptCount val="{len(values)}"/>{points}</c:numLit></c:{tag}>'

    for kind, source in (("scatter", line), ("bubble", bar)):
        xs = iter(([1, 3.5, 10, 18], [3, 10, 15, 23]))
        xy = re.sub(r"<c:cat>.*?</c:cat>", lambda _: numbers("xVal", next(xs)), source)
        xy = change(xy, ("catAx", "valAx"), ("<c:val>", "<c:yVal>"), ("</c:val>", "</c:yVal>"))
        if kind == "scatter":
            for style in ("marker", "smoothMarker", "lineMarker"):
                yield "line", "xy-" + style, change(xy, ("lineChart", "scatterChart"),
                    ('<c:grouping val="standard"/>', f'<c:scatterStyle val="{style}"/>'))
        else:
            yield "bar", "bubble", change(xy, ("barChart", "bubbleChart"),
                ('<c:barDir val="col"/><c:grouping val="clustered"/>', '<c:bubbleScale val="120"/>'),
                ("</c:ser>", numbers("bubbleSize", [12, 0, 4, 50]) + "</c:ser>"))
    for style in ("standard", "marker", "filled"):
        yield "bar", "radar-" + style, change(bar, ("barChart", "radarChart"),
            ('<c:barDir val="col"/><c:grouping val="clustered"/>', f'<c:radarStyle val="{style}"/>'))
    yield "line", "edge-clipped", change(line, ('<c:axId val="1002"/><c:scaling>',
        '<c:axId val="1002"/><c:scaling><c:min val="23"/><c:max val="52"/>'))
    yield "line", "split-domain", change(line, ('<c:majorGridlines/>',
        '<c:majorGridlines/><c:crossBetween val="midCat"/>'))
    yield "bar", "bar-reversed", change(bar, ('val="minMax"', 'val="maxMin"'))
    yield "line", "order", change(line, ('<c:order val="0"/>', '<c:order val="9"/>'))
    yield "line", "auto", re.sub(r"<c:spPr>.*?</c:spPr>", "", line)
    # One column series and one overlaid line. Check a shared axis and
    # a second pair whose value labels need extra room on the right.
    def series(source):
        return re.findall(r"<c:ser>.*?</c:ser>", source, re.S)

    columns = change(bar, (series(bar)[1], ""))
    overlay = re.search(r"<c:lineChart>.*?</c:lineChart>", line, re.S)[0]
    overlay = change(overlay, (series(line)[0], ""))
    overlay = re.sub(r"<c:v>(\d+)</c:v>", lambda m: f"<c:v>{int(m[1])*100}</c:v>", overlay)
    yield "bar", "combo", change(columns, ("</c:barChart>", "</c:barChart>" + overlay))
    axes = re.search(r"<c:catAx>.*?</c:valAx>", columns, re.S)[0]
    secondary = change(axes, ('axPos val="b"', 'axPos val="t"'),
                       ('axPos val="l"', 'axPos val="r"'), ('<c:majorGridlines/>', ''))
    def second(source):
        return change(source, ('val="1001"', 'val="2001"'), ('val="1002"', 'val="2002"'))

    yield "bar", "combo-secondary", change(columns, ("</c:barChart>", "</c:barChart>" + second(overlay)),
                                            ("</c:plotArea>", second(secondary) + "</c:plotArea>"))


def prepare(kind, name, content):
    path = ROOT / (name + ".docx")
    with zipfile.ZipFile(docx.fixtures / f"t25_chart_{kind}.docx") as original, zipfile.ZipFile(path, "w") as out:
        for part in original.infolist():
            data = content.encode() if part.filename == PART else original.read(part)
            out.writestr(part, data)
    ref = ROOT / "hs" / name
    ref.mkdir(parents=True, exist_ok=True)
    with (ref / "run.log").open("w") as log:
        subprocess.run([docx.root / "reference", "--dump", ref.with_suffix(".json"),
                        "--pages-dir", ref, "--dpi", "96", path], check=True, stderr=log, stdout=log, timeout=30)
    return path


def region(side, name):
    # The 5-inch chart starts at the one-inch page margin below the
    # two introduction paragraphs. Include a narrow band for overflow.
    with Image.open(ROOT / side / name / "page-1.png") as im:
        rgb = np.asarray(im.convert("RGB"), dtype=np.int32)[172:492, 88:584]
    assert rgb.shape == (320, 496, 3)
    return rgb


def difference(a, b):
    return np.sum((a-b)**2, axis=2) > 3*(255*0.15)**2


def reversed_data():
    # Cmedit.Chart's horizontal collision check visits Q1 first at the
    # right and suppresses Q2-Q4. Reverse the point indices instead of
    # the category axis to get the same plot with all four labels.
    bar = change(xml("bar"), ('<c:axId val="1002"/><c:scaling><c:orientation val="minMax"/>',
                              '<c:axId val="1002"/><c:scaling><c:orientation val="maxMin"/>'))
    return re.sub(r'<c:pt idx="([0-3])">', lambda m: f'<c:pt idx="{3-int(m[1])}">', bar)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--reuse", action="store_true", help="keep the generated inputs and reference pages")
    args = parser.parse_args()
    ROOT.mkdir(parents=True, exist_ok=True)
    files = [ROOT / (name + ".docx") if args.reuse else prepare(kind, name, xml)
             for kind, name, xml in variants()]
    assert len(set(files)) == len(files)
    if not args.reuse:
        prepare("bar", "bar-reversed-data", reversed_data())
    docx.draw(files, ROOT)
    rows = []
    for path in files:
        name = path.stem
        data = docx.score(name, directory=ROOT)
        if not (data[1] == data[2] == 1 and data[3] == "True" and data[4] == data[5] == data[6]
                and data[10] == data[11] == data[12] and data[13] == data[14] == 6):
            raise AssertionError(data)
        ref, ours = region("hs", name), region("rs", name)
        assert np.count_nonzero(ref.min(axis=2) < 192) > 300
        direct = difference(ref, ours)
        changed = np.count_nonzero(direct)
        if name == "bar-reversed":
            # Any direct differences must be in the category label band.
            y, x = np.where(direct)
            assert np.all((y >= 252) & (y < 274) & (x < 380))
            changed = np.count_nonzero(difference(region("hs", "bar-reversed-data"), ours))
        rows.append((name, changed, f"{100*changed/(320*496):.4f}", data[6], data[12], data[14],
                     np.count_nonzero(direct)))
        print(*rows[-1])
    with (ROOT / "parity.tsv").open("w") as output:
        writer = csv.writer(output, delimiter="\t", lineterminator="\n")
        writer.writerow(["fixture", "changed_pixels", "changed_pct", "word_boxes", "selection_boxes", "copies",
                         "unmodified_reference_changed_pixels"])
        writer.writerows(rows)
    print(f"Compared {len(rows)} embedded charts and {len(rows)*6} selections")
    if any(float(row[2]) >= 0.1 for row in rows):
        raise SystemExit("At least 0.1% of a chart region exceeded the colour tolerance")


if __name__ == "__main__":
    main()
