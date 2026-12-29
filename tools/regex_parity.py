"""Compare matches and replacements with the original CMeDit regex engine."""
from collections import Counter
import os
import random
import subprocess
import sys

TEMPLATES = ["!", "$0", "$&", "$2:$1", r"\1-\2", r"\n$1\t$$", r"\\$0", "$9", "$$-$", ""]
ATOMS = [".", "a", "b", "A", "0", "a", r"\d", r"\s", r"\w", r"\D", r"\W", r"\S",
         "[0-Z]", "[A-z]", "[^a-b]", "[a-ce]", "[c-a]", "[a-]", "[]a]", r"[\w-]",
         r"\b", r"\B", "^", "$", "ß", "漢", "Σ", r"\t", r"\.", "😀", "é"]
QUANTIFIERS = ["", "", "", "?", "*", "+", "??", "*?", "+?", "{0,3}", "{2}", "{,2}",
               "{2,}", "{1,3}?", "{0}"]
ALPHABET = "abac aB  0339-xZ\t,;[].?!_()ßéÈΣσ漢😀"


def cases(n):
    for pattern in ("[0-Z]", "[A-z]", "[z-a]", "[]]", "[]a]", "[^]0-9]", r"[\w-a]",
                    r"[\s-z]", "(a*)*", "^|$", "(a|ab)(a?)", "((a)?b)+", r"\b(?:[\w]+)\b",
                    "(ab|a)*?b", "(a{2,3}?)(b*)", "((a?)*)", "((a|)*)", "(((a)+)?)*",
                    "(abc", "(", "[ab", "\\", "[", "*a", "(?=a)", "a**", "(?:)", "a{2,"):
        for case in (0, 1):
            yield case, pattern, r"($0)[$1,$2,\3]", "aababa _[`] 09xyZ! ABC\té"
    for pattern in ("k", "i", "ß", "[A-Z]", "[a-z]", r"\s+", r"\w+", r"\b", r"\d+",
                    "a{3,2}", "a{0,0}", "(?:b){3,1}", "a{20000}", "a{20001}"):
        for case in (0, 1):
            yield (case, pattern, "$0",
                   "aaaaa K İ ı A_ßςΣ漢١0 ℹ\ufe0f ॐ नमस्ते \x85\u2028\u2029\u00a0\t")
    rng = random.Random(0xC0DE5)

    def expression(depth):
        def term():
            if depth and rng.randrange(3) == 0:
                group = rng.choice(("(", "(", "(?:"))
                atom = group + expression(depth-1) + ")"
            else:
                atom = rng.choice(ATOMS)
            return atom + rng.choice(QUANTIFIERS)
        return "|".join("".join(term() for _ in range(rng.randint(1,3)))
                        for _ in range(rng.choice((1,1,1,2))))

    for _ in range(n):
        yield (rng.randrange(2), expression(2), rng.choice(TEMPLATES),
               "".join(rng.choices(ALPHABET, k=rng.randrange(36))))


def run(count):
    tests = list(cases(count))
    data = "".join(" ".join(map(str,[case,*map(ord,p),-1,*map(ord,t),-1,*map(ord,s)]))+"\n"
                   for case,p,t,s in tests)

    def trace(*command):
        return subprocess.check_output(command,input=data,text=True).splitlines()
    expected = trace("target/hs-oracle", "regex")
    actual = trace(os.environ.get("CMEDIT_REGEX_TRACE", "target/release/examples/regex_trace"))
    problems = Counter()
    for test, ref, got in zip(tests, expected, actual, strict=True):
        if ref != got:
            kind = "compile" if "invalid" in (ref, got) else (
                "match" if ref.split("|")[0] != got.split("|")[0] else "replacement")
            problems[kind] += 1
            if problems[kind] <= 6:
                print(kind, repr(test), "\n  Haskell", ref[:135], "\n  Rust   ", got[:135])
    if problems:
        print("Different", dict(problems))
    print(f"Matched {len(tests)-sum(problems.values()):,}/{len(tests):,} regex searches and replacements")
    return int(bool(problems))


if __name__ == "__main__":
    raise SystemExit(run(int(sys.argv[1]) if len(sys.argv)>1 else 1000))
