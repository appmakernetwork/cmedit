"""Compare link grouping, scalar offsets and exact URIs with CMeDit.Link."""
import random
import subprocess
import sys


def samples(count):
    yield from ("/tmp/a b.txt", "/tmp/café.txt", "d.txt", "cmedit://Manual.md",
                "C:\\dir\\f.txt", "see https://example.com/x. end", "(https://a.b/c)",
                "https://en.wikipedia.org/wiki/Foo_(bar)", "http:// nope",
                "nothing to see here", "https://a.b/1 and http://c.d/2")
    rng = random.Random(0xC0ED17)
    starts = ["", "See ", "中 ", "`", "λ (", "🐚 🗂 ", "://", "/tmp/", "D:\\", "z:/"]
    schemes = ["https://", "http://", "ftp://", "HTTP://", "http", "", "https://["]
    atoms = ["a", "Ä", "π", "e\u0301", "🍎", "path", "<", "]", "(", "\x1b", "\x7f",
             "#", " ", "\t", "?q=", "%20", "[", "=", "@", "':", "`", "&", "~", "!", "$", "\\"]
    for _ in range(count):
        source = rng.choice(starts)
        for _ in range(rng.randint(1, 4)):
            source += rng.choice(schemes)
            source += "".join(rng.choices(atoms, k=rng.randrange(16)))
            source += rng.choice([".)", "?!", "}", ",", ". ", "\t", " / ", ""])
        yield source


cases = list(samples(int(sys.argv[1]) if len(sys.argv) > 1 else 500))
wire = "".join(" ".join(str(ord(c)) for c in line) + "\n" for line in cases).encode("ascii")
def run(*cmd):
    rows = subprocess.run(cmd, input=wire, check=True, capture_output=True).stdout.splitlines()
    assert len(rows) == len(cases)
    return rows

hs = run("target/hs-oracle", "links")
rs = run("target/release/examples/link_trace")
diff = [i for i, (a, b) in enumerate(zip(hs, rs)) if a != b]
for i in diff[:3]:
    print(i, repr(cases[i]), hs[i][:256], rs[i][:256])
if diff:
    sys.exit(f"{len(diff)} mismatches out of {len(cases)} inputs")
print(f"{len(cases):,} path and URL inputs matched including OSC 8 IDs")
