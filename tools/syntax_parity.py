"""Compare each token boundary, class and carry state with Cmedit.Syntax."""
from collections import Counter
import os
from pathlib import Path
import random
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
SAMPLES = {
    "sql": ['SELECT "a""b", 521, jsonb FROM t WHERE x = 1.4e2 -- note',
            "DO $fn$ BEGIN RAISE NOTICE 'I''m", "here'; END $fn$;", "/* block", " */ int4 $$ $$"],
    "py": ["@pkg.decorator(x)", "def f(x: list): # note", "    return rf'''α", "β''' + len(x)",
           'b"hi\\\\" + r"hello', 'closed" + abs(1_000)'],
    "md": ["# Title", "  > note", "  - item **strong** and *em* _no_ __yes__",
           "see [link](https://e.org/a) and `x`", "  ~~~js", " * a", "```", "[x](bad"],
    "html": ["<html><h1 lang='en' data-id=\"3\">R&amp;D</h1>", "<!-- opening", "--> <a ",
             "title='x' href='/'>link</a>", "&lt; &#x42; &really_long_entity;"],
    "js": ["@service.name", "function foo($x: string) { /*", " */ const b=`a\\`", 'b`; return "s',
           'more" + undefined; } // comment'],
    "css": ["@media screen { #ab90ff { color : #123; --var: 50%; $font-name: red!important; }}",
            "/* open", " */ .x { content: 'hi", "again'; } // done"],
    "sh": ['#!/bin/sh', 'for p in "$@"; do echo \x24{p#x} $? $1 $name; done', "var='open", "end' # fin"],
    "json": ['{"str" : "x", "more":null, "n":-1.2e+10, "flag":true}', '// note', '"unclosed', 'x": 1'],
    "yaml": ["value: YES # a", "- &a null", " - *a", "a.b: ON", "url:https://x", "foo:"],
    "toml": ["[package.toml]", 'build-args = [1, "hello"]', "day = 2024-09-10T11:10:08Z", "ok=true"],
    "ini": ["[section]", "key.name = 3", "; comment", ".value: 'hi' # comment"],
    "ftl": ["<#if user??><a class='x'>\x24{user.name}</a></#if>", "<#-- hello", " --> <@include file/>"],
    "jinja2": ["{% if value %}<b>{{ value }}</b>{% endif %}", "{# comment", "x #} <span", " data-m='2'>"],
    "hs": ["{-# LANGUAGE LambdaCase #-}", "module Test where", "{- a {- b", "c -}", "-} foldl' x",
           'putStrLn "str\\', '\\ing"', "a --> b -- comment", "f 'a' = Just '\\n'", "x = 'Foo"],
    "rtf": [r"{\rtf1\ansi{\b A\'3f}\par}", r"\fs24\cf-1\u945? \{ \} \\"],
    "csv": ['a,b,"hello,123",42', '"one""two",😃,\t4', '"open', 'end",7'],
    "zip": ["bundle.zip  7 entries", "───────", "├── folder/  ", "│   └── a.txt  1234 bytes", "└── file  18  Store"],
}
EXTRA = {"markdown":"md","htm":"html","xml":"html","svg":"html","mjs":"js",
         "cjs":"js","jsx":"js","ts":"js","tsx":"js","scss":"css","less":"css",
         "bash":"sh","yml":"yaml","conf":"ini","cfg":"ini","jinja":"jinja2","j2":"jinja2",
         "tsv":"csv","jar":"zip","odt":"zip","DOCX":"zip","XLSX":"zip","epub":"zip"}


def documents(n):
    for ext, lines in SAMPLES.items():
        yield ext, lines
        yield ext, ["", "é界🙂", "1 + two    = 3.0", "--x /* y", "*/ 1", " '", "end' #"]
    for ext, kind in EXTRA.items():
        yield ext, SAMPLES[kind]
    yield "sql", ["/*", "*/" + "x"*19999, "end */ SELECT 1"]
    yield "py", ["x = '''a", "b"*20000, "c'''"]
    rng = random.Random(4489)
    alphabet = "abcdXYZ_~0123-+.!@#$%^&*()[]{}<>/?\\'\"\t;: `界éλ№ᾀ🙂\u0301"
    words = ["if","True","False","false","node","style","array","async","await","SELECT",
             "nothing","class","let","Int","name","$v$","!!!","foo.bar","map","key","123_456",
             "/*","*/","--","/*/","###", "<!--", "-->", "'''", "→", "->", "#}", "<#", "Σ",
             "```", "  "," \t","NULL","\x24{","{%", "}}", "a-b", "a:b", "12%", "é", "λ","e\u0301"]
    for i in range(n):
        ext = list(SAMPLES)[i % len(SAMPLES)]
        lines = []
        for _ in range(rng.randint(1,6)):
            pieces = [rng.choice(alphabet) if rng.randrange(4) else rng.choice(words)
                      for _ in range(rng.randint(0,42))]
            lines.append("".join(pieces))
        yield ext, lines


def main():
    wire, sources = [], []
    for ext, lines in documents(int(sys.argv[1]) if len(sys.argv)>1 else 550):
        wire.append("")
        for line in lines:
            wire.append(ext+" "+" ".join(map(str,map(ord,line))))
            sources.append((ext,line[:160]))
    data = ("\n".join(wire)+"\n").encode()
    def run(cmd):
        return subprocess.run(cmd, input=data, capture_output=True, check=True).stdout.splitlines()
    hs = run([ROOT/"target/hs-oracle","syntax"])
    rs = run([os.environ.get("SYNTAX_TRACE", ROOT/"target/release/examples/syntax_trace")])
    assert len(hs) == len(rs) == len(sources), (len(hs), len(rs), len(sources))
    errors = Counter()
    for i, ((ext,src), expected, got) in enumerate(zip(sources, hs, rs)):
        if expected == got:
            continue
        if errors[ext] == 0 and sum(errors.values()) < 120:
            print(f"{ext}:{i} {src!r}")
            print(f"    reference {expected[:240].decode()}")
            print(f"    Rust      {got[:240].decode()}")
        errors[ext]+=1
    print(f"Syntax: {len(hs)-sum(errors.values()):,}/{len(hs):,} lines agree on every run and end state, "
          f"{len(SAMPLES)} lexers and {len(EXTRA)} extension aliases")
    if errors:
        raise SystemExit(f"Different lines by extension: {dict(errors)}")


if __name__ == "__main__":
    main()
