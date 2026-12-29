"""Compare first declaration columns and language detection with CMeDit."""
from pathlib import Path
import random
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
SHAPES = {
    "py pyw": ["def @():", "async def @(x)", "class @(X)", "def _@", "not def @"],
    "js jsx ts tsx mjs cjs vue": [
        "function @()", "export async function* @", "@: async (x) => x",
        "@ = function(x)", "@ = asyncX", "static async @() {", "get @ () {",
        "@ === ()", "@ => (", "@ = (", "@: (", "@: function_", "var @",
        "let @_2", "foo; const @", "foo.@ = function ()", "class @",
    ],
    "sql psql pgsql": [
        "CREATE FUNCTION @()", "CrEaTe OR REPLACE PROCEDURE db.abc.$t.@(x)",
        "create function public.@", "CREATE FUNCTION schema .@",
        "CREATE TABLE @", "select @()", "DROP FUNCTION @()", "CREATE PROCEDURE x_@",
    ],
    "hs": ["@ :: a", "@ a b = x", "@ x =", "data @", "type @", "class @", "newtype @", "dataType @"],
    "sh bash": ["@ ( ) {", "function @", "function @()", "function @ {", "@ (x)", "@=$(echo @)"],
    "rb": ["def self.@", "def @", "class @", "module @", "x.def self.@", "module x.@"],
    "php": ["public function @(", "trait @", "abstract class @", "interface @", "const @=", "$x=@()"],
    "go": ["func @(", "func (x *Thing) @(", "func ( ) @", "type @ struct", "typex @"],
}


def cases(n):
    for record in (ROOT / "tests/fixtures/definitions.tsv").read_text().splitlines():
        _, ext, name, line, _ = record.split("\t")
        yield f"a.{ext}", name, line
    for file in (".py", "dir.go/a", "dir/user.min.JS", "dir/.temp.py", "a.php.bak", "a."):
        yield file, "x", "function x"
    yield "a.sh", "f", "f(\t)"
    yield "a.sql", "éclair", "CREATE FUNCTION public.ÉCLAIR()"
    yield "a.sql", "İndex", "CREATE PROCEDURE 界.$x.index()"
    yield "a.ts", "f", "f(); " * 400 + "const f = 1"
    yield "a.js", "z", "z." * 600 + "function z()"
    rng = random.Random(375124)
    names = ["f", "foo", "if", "with", "Δ", "ɤ", "café", "ϴ", "İd", "_X", "word_22", "σς",
             "Å", "返す", "雪", "Σ", "K", "ℝ", "k", "str_۴", "น", "ß", "ł", "é", "𝒻"]
    spaces = [" ", "  ", "\t", "\f", "\v", "\u00a0", "\u2003", "\u2028", "\u0085", "\u2029"]
    for _ in range(n):
        exts = rng.choice(list(SHAPES))
        ext = rng.choice(exts.split())
        path = "src/sub.dir/name." + (ext.upper() if rng.random() < .25 else ext)
        name = rng.choice(names)
        form = rng.choice(SHAPES[exts])
        if rng.random() < .3:
            form = form.replace(" ", rng.choice(spaces))
        spelling = name
        if rng.random() < .3:
            spelling = rng.choice([name.lower(), name.upper(), name.swapcase()])
        prefix = rng.choice(["", "", "", "\t", " ", rng.choice(spaces), "/* @ */ ", "@(); ", "α ", "x; "])
        suffix = rng.choice(["", "", " ", "\t", " // note", "; function @()", rng.choice(spaces)])
        line = (prefix + form + suffix).replace("@", spelling)
        yield path, name, line


def main():
    rows = list(cases(int(sys.argv[1]) if len(sys.argv)>1 else 2000))
    data = "".join("\t".join(row) + "\n" for row in rows).encode()
    ref = subprocess.check_output([ROOT/"target/hs-oracle", "definition"],input=data).splitlines()
    rust = sys.argv[2] if len(sys.argv)>2 else ROOT/"target/release/examples/definition_trace"
    got = subprocess.check_output([rust],input=data).splitlines()
    assert len(ref)==len(got)==len(rows)
    bad = [(r,a,b) for r,a,b in zip(rows,ref,got) if a!=b]
    for r,a,b in bad[:12]:
        print(f"{str(r)[:105]}  Haskell {a!r} Rust {b!r}")
    print(f"Definition: {len(rows)-len(bad):,}/{len(rows):,} first declaration columns and language classifications matched")
    if bad:
        sys.exit(1)


if __name__=="__main__":
    main()
