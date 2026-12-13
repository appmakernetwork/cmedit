"""Run generated XLSX cells through both the original reader and --convert."""
import csv
import io
import os
from pathlib import Path
import random
import re
import subprocess
import sys
import tempfile
from xml.sax.saxutils import escape
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]


def samples(n):
    # F1:F5 are intentionally mutually dependent. E1 has a stale cache.
    yield from [
        "F2+1", "SUM($A$1:A5)", "SUM(F1:F2)", "F5", "F4", "F6", "SUM(F7:F7)",
        "E1", "IF(FALSE,F9,77)", "IF(TRUE,3,XIRR(A1:A2,B1:B2))",
        "SUM(A1:A5", "TODAY()", "Tax+1", "", "1+2*3^2", "(2+3)*4^2-10/4",
        "-2^2", "2^3^2", "50%*A1", "=.5+0.25", "0.1+0.2", "1E-15", "-4.11e20",
        "SUM(1:2)", "SUM(A:A)", "SUM(A5:A2)", "SUM('Other Sheet'!A:A)",
        "SUM('other sheet'!1:1)", "'Other Sheet'!B2+Calc!A2", "Missing!D4",
        "SUM(B1:B4,TRUE)", "MIN(B1:B5)", "MAX(A1:B5)", "PRODUCT(A2:A5)",
        "AVERAGE(A1:A5)", "AVERAGE(X1:X5)", "MEDIAN(A1:A4)", "MEDIAN(A1:A5)",
        "COUNT(A1:D5)", "COUNTA(A1:D5)", "COUNTBLANK(A1:D5)", "SUMPRODUCT(A1:A5,C1:C5)",
        "SUMPRODUCT(A1:A5,A1:A5)", "SUMPRODUCT(A1:A5)",
        "IFERROR(A1/0,42)", "IFNA(MATCH(33,A1:A5,0),44)", "IFNA(1/0,5)",
        "IF(AND(TRUE(),NOT(FALSE()),OR(1,2)),5,1/0)", "IF(0,12)", "IF(1;2;3)",
        'SUMIF(A1:A5,">=20")', 'AVERAGEIF(B1:B5,"row*",A1:A5)',
        'COUNTIF(B1:B5,"*w?")', 'COUNTIF(B1,"*a*a*b")', 'COUNTIF(B1:B5,"R?W*")',
        "ABS(-1)", "ROUND(10/3,2)", "ROUNDUP(-.1)", "ROUNDDOWN(-123,-1)",
        "INT(-4.1)", "TRUNC(-4.1)", "MOD(-17,5)", "POWER(3,4)", "SQRT(-3)",
        "SIGN(-7)", "EXP(1)", "LN(0)", "LOG10(100)", "PI()", "CEILING(-2.1,1)",
        "FLOOR(-2.1,1)", 'LEN("界✨")', "LEFT(B1)", "RIGHT(B2,2)", "MID(B3,2,2)",
        'UPPER("café")', 'LOWER("AÉ")', 'TRIM("  a   b ")', 'CONCATENATE(B1,"-",B2)',
        'CONCAT(B1:B3,"-",A1)', 'REPT("hi",4)', 'SUBSTITUTE("aXbXc","X","-",2)',
        'TEXTJOIN(", ",TRUE,A1:D5)', 'TEXTJOIN(";",FALSE,D1:D5)', 'LEN(REPT("x",32767))',
        'REPT("x",32768)', 'REPT("x",1E+300)', 'LEN(REPT("x",20000)&REPT("y",12767))',
        'SUBSTITUTE(REPT("x",32767),"x","xxx")', '"a""b"&D3', "D3", "D4",
        "VLOOKUP(25,A1:B4,2)", "VLOOKUP(25,A1:B4,2,FALSE)", "HLOOKUP(10,A1:B5,2,FALSE)",
        "INDEX(A1:B5,MATCH(30,A1:A5,0),2)", "INDEX(B1:B5,4)", "INDEX(A1:B5,2,3)",
        "ISBLANK(X1)", 'ISBLANK("")', "ISNUMBER(A1)", "ISTEXT(B1)", "ISERROR(1/0)",
        'N("7")', 'N(TRUE)', 'N("text")', "ISERROR(F5)", "ISBLANK(F10)", "IFERROR(F5,1)",
    ]
    rng = random.Random(37391)
    for _ in range(n):
        a, b = rng.randint(-120, 120), rng.randint(-50, 50)
        x, y = rng.randint(1, 5), rng.randint(1, 5)
        f = rng.choice(["ABS", "SIGN", "INT", "TRUNC", "ROUND", "ISNUMBER", "SQRT", "N"])
        g = rng.choice(["SUM", "COUNT", "COUNTA", "COUNTBLANK", "PRODUCT", "MAX",
                        "MIN", "MEDIAN", "AVERAGE", "CONCAT"])
        op = rng.choice(["+", "-", "*", "/", "=", "<", ">", "<>", ">=", "<=", "&"])
        pattern = "".join(rng.choices("rwo123*?ROW", k=rng.randint(1, 8)))
        yield rng.choice([
            f"{f}(({a}){op}({b}))", f"{g}(A{x}:C{y},{a})", f"IF(A{x}{op}{b},B{y},C{x})",
            f"ROUND({a}*{b}%/{x},{y})", f"IFERROR(MOD({a},{b}),A{y})",
            f'COUNTIF(B1:B5,"{pattern}")', f'SUMIF(A1:A5,">={a}",C1:C5)',
            f"VLOOKUP({a},A1:D5,{x},FALSE)", f"MATCH({a},A1:A5,{b})",
            f"INDEX(A1:D5,{x},{y})", f"SUMPRODUCT(A{x}:A{y},C1:C5)",
            f"LEFT(B{x}, {y})&RIGHT(B{y}, {x})", f'REPT("🧊",{x})&D{y}',
            f"{f}(A{x} {op} C{y})", f'COUNTIF("row{x}","{pattern}")',
            f"SUM('Other Sheet'!A1:B{x})+A{y}", f"IFERROR({a}/{b},F2)", f"{a}{op}{b}",
        ])


def worksheet(rows):
    out = ["<worksheet><sheetData>"]
    for i, cells in enumerate(rows, 1):
        out.append(f'<row r="{i}">')
        for j, (cached, formula) in enumerate(cells):
            out.append(f'<c r="{chr(65 + j)}{i}">')
            if formula is not None:
                out.append(f"<f>{escape(formula)}</f>")
            if cached is not None:
                out.append(f"<v>{escape(str(cached))}</v>")
            out.append("</c>")
        out.append("</row>")
    out.append("</sheetData></worksheet>")
    return "".join(out)


def main():
    formulas = list(samples(int(sys.argv[1]) if len(sys.argv) > 1 else 1000))
    rows = []
    for i, src in enumerate(formulas):
        values = [(i + 1) * 10, f"row{i+1}", i - 2, ["true", None, 'a"b,c', "line\nbreak", "FALSE"][i]] if i < 5 else []
        rows.append([(v, None) for v in values] + [(None, None)] * (4-len(values))
                    + [("999", "2+2") if i == 0 else (None, None), (None, src)])
    sheet = worksheet(rows)
    lookup = worksheet([[(7, None), (None, "Calc!A1/2")], [(2, None), (None, "A2+B1")]])
    with tempfile.TemporaryDirectory() as tmp:
        d = Path(tmp)
        env = dict(os.environ, HOME=tmp, XDG_CONFIG_HOME=tmp, XDG_CACHE_HOME=tmp, XDG_STATE_HOME=tmp)
        for k in ["CMEDIT_SOCKET", "DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR"]:
            env.pop(k, None)
        a, b, book = d/"a.xml", d/"b.xml", d/"book.xlsx"
        a.write_text(sheet)
        b.write_text(lookup)
        with ZipFile(book, "w", ZIP_DEFLATED) as z:
            z.writestr("xl/workbook.xml", '<sheets><sheet name="Calc"/><sheet name="Other Sheet"/></sheets>')
            z.writestr("xl/worksheets/sheet1.xml", sheet)
            z.writestr("xl/worksheets/sheet2.xml", lookup)
        hs = subprocess.check_output([ROOT/"target/hs-oracle", "formula", a, b], env=env, text=True, stdin=subprocess.DEVNULL)
        rust = subprocess.run([ROOT/"cmedit-rs", "--convert", "--sheet", "1", book],
                              env=env, text=True, capture_output=True, check=True)
    names, counts, *reference = hs.splitlines()
    missing = set(names.split()) - set(re.findall(r"([A-Z0-9]+)\(", "\n".join(formulas)))
    assert not missing, missing
    observed = list(csv.reader(io.StringIO(rust.stdout)))
    assert len(observed) == len(reference) == len(formulas), (len(observed), len(reference), rust.stderr)
    errors = []
    for row, (src, expected, got) in enumerate(zip(formulas, reference, observed), 1):
        want = ["".join(chr(int(c)) for c in part.split(",") if c) for part in expected.split(";")]
        if want != got:
            errors.append(f"row {row} {src!r}   Haskell {want!r}   Rust {got!r}"[:320])
    if errors:
        print("\n".join(errors[:10]))
        raise SystemExit(f"{len(errors)} rows differed")
    yes, no = counts.split()
    assert f"{yes} formulas computed, {no} not computed" in rust.stderr, (counts, rust.stderr)
    print(f"XLSX parity: {len(formulas):,} formula rows + 2 dependencies, {len(names.split())} functions, "
          f"{yes} computed, {no} unanswered, cached value preserved")


if __name__ == "__main__":
    main()
