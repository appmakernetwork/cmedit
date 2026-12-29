"""Drive identical physical table keys and clipboard callbacks through both editors."""
from collections import Counter
from io import StringIO
from pathlib import Path
import csv
import os
import random
import subprocess
import sys

KEYS = {
    "enter": "\r", "newline": "\x1b[13;2u", "esc": "\x1b", "tab": "\t",
    "backtab": "\x1b[Z", "delete": "\x1b[3~", "backspace": "\x7f",
    "copy": "\x03", "cut": "\x18", "undo": "\x1a", "redo": "\x19",
    "edit": "\x1bOQ", "sort": "\x1bs", "delrow": "\x1b[3;5~",
    "delcol": "\x1b\x7f", "above": "\x1b[1;3A", "below": "\x1b[1;3B",
    "before": "\x1b[1;4D", "after": "\x1b[1;4C",
}
MOVE_KEYS = []
for name, code in zip(("up", "down", "right", "left", "home", "end"), "ABCDHF"):
    MOVE_KEYS.append(name)
    KEYS[name] = f"\x1b[{code}"
    for mod, n in [("shift", 2), ("ctrl", 5), ("extend", 6)]:
        MOVE_KEYS.append(mod + "-" + name)
        KEYS[mod + "-" + name] = f"\x1b[1;{n}{code}"

SAMPLE = 'head,price,note\nAlex,10,"one\ntwo"\nB,2,\nX,7,Y'
RAGGED = 'name,age,place,role\nJoe\nA,,\nBob,3,NY'
CASES = [
    (SAMPLE, ["down", "edit", "home", "界", "left", "delete", "end", "backspace",
              "newline", "λ", "up", "right", "down", "enter", "undo", "redo"]),
    (SAMPLE, ["down", "right", "shift-right", "shift-down", "copy", "cut",
              "undo", "redo", "undo", "right", "edit", "x", "esc", "redo"]),
    (SAMPLE, ["ctrl-right", "shift-left", "shift-down", "p:X", "copy", "p:A,B\nC,D",
              "copy", "p:too,many,columns", "undo", "redo", "esc"]),
    (RAGGED, ["down", "end", "x", "esc", "edit", "λ", "enter", "undo", "redo",
              "below", "after", "delcol", "delrow", "undo", "undo", "redo"]),
    (RAGGED, ["down", "right", "p:1,2\n3", "ctrl-home", "extend-end", "copy",
              "delete", "copy", "undo", "undo", "redo"]),
    (SAMPLE, ["down", "right", "sort", "sort", "undo", "redo", "sort",
              "ctrl-end", "tab", "ctrl-home", "backtab"]),
    ('"redundant",B,""\n1,"X,Y","ab""cd"', ["extend-end", "copy", "esc", "p:hello"]),
    ('"🙂",""\n"x\ny","B"', ["x", "tab", "界", "backtab", "🙂", "tab", "delete", "undo", "redo"]),
    ('""', ["before", "delrow", "undo", "redo"]),
    ('"a"\t"b"\n"c"\t"d"', ["p:x\ty\nz\tw", "p:a\tb\nc\td", "undo", "redo"]),
    ('"only",row', ["edit", "x", "sort", "esc", "undo", "redo"]),
    (SAMPLE, ["down", "A", "sort", "sort", "undo", "undo", "undo", "redo"]),
    ("α\tβ\tγ\n\tλ", ["ctrl-end", "above", "before", "below", "delrow", "delcol",
                     "p:1\t2\n3\t4", "ctrl-home", "extend-end", "copy"]),
    ("a", ["above", "below", "after", "before", "ctrl-end", "x", "enter", "delrow",
           "delcol", "undo", "redo"]),
    ("", ["delcol", "delrow", "enter", "x", "backspace", "enter", "undo", "redo"]),
]


def random_case(rng):
    sep = rng.choice(",\t")
    buf = StringIO(newline="")
    writer = csv.writer(buf, delimiter=sep, lineterminator="\n",
                        quoting=rng.choice([csv.QUOTE_MINIMAL, csv.QUOTE_ALL]))
    values = ["a", "B", "界", "🙂", "1", "3.5", "-2", "10", "  ", "", "as\ndf", "1,2", 'a"b', "q|p"]
    for _ in range(rng.randint(1, 6)):
        writer.writerow(rng.choices(values, k=rng.randint(1, 5)))
    text = buf.getvalue()[:-1]
    actions = []
    for _ in range(rng.randint(6, 24)):
        category = rng.randrange(10)
        if category < 4:
            actions.append(rng.choice(MOVE_KEYS))
        elif category < 6:
            actions.append(rng.choice(["above", "below", "delrow", "before", "after", "delcol", "sort"]))
        elif category < 8:
            actions.extend(rng.choice([["edit", "left", "λ"], ["A", "b"], ["edit", "newline"],
                                       ["x", "backspace"], ["界"], ["edit", "home", "delete"]]))
            actions.append(rng.choice(["esc", "enter", "tab", "backtab"]))
        elif category == 8:
            actions.append("p:" + rng.choice(["text", "", "1!2\n3!4\n", "α!β!γ", "3!4\n5",
                                               '"x!y"', "a\nb"]).replace("!", sep))
        else:
            actions.append(rng.choice(["copy", "cut", "delete", "backspace", "undo", "redo", "esc"]))
    return sep, text, actions


def line(case):
    sep, text, actions = case
    def codes(s):
        return " ".join(str(ord(c)) for c in s)
    yield ("@t " if sep == "\t" else "@c ") + codes(text)
    for action in actions:
        if action.startswith("p:"):
            yield "p " + codes(action[2:])
        else:
            yield " ".join(map(str, KEYS.get(action, action).encode()))


def check(cases):
    data = ("\n".join(s for case in cases for s in line(case)) + "\n").encode()
    def run(*cmd):
        return subprocess.run(cmd, input=data, stdout=subprocess.PIPE, check=True).stdout.decode().splitlines()
    hs = run("target/hs-oracle", "table")
    rs = run(os.environ.get("CMEDIT_TABLE_TRACE","target/release/examples/csv_trace"), "--table")
    assert len(hs) == len(rs) == data.count(b"\n")
    source, states = zip(*(s.split("\t", 1) for s in rs))
    return hs, states, [bytes.fromhex(s).decode() for s in source]


def mismatches(a, b):
    if "text" in (a,b):
        return ["view"]
    names = "row column anchor-y anchor-x edit dirty undo redo copy widths cells".split()
    def fields(s):
        meta, clip, widths, cells = s.split("|", 3)
        return [*meta.split(), clip, widths, cells]
    return [label for label, x, y in zip(names, fields(a), fields(b)) if x != y]


def sort_cases(n):
    """Independently shuffled typed, mixed and Unicode columns with stable row IDs."""
    rng = random.Random(20041215)
    kinds = [
        ["5", ".5", "+5", "-.5", "- 5", "05", "1.", "1.e2", "+1e2", "1e02", "-1E+02",
         "0x14", "0o13", "Infinity", "-Infinity", "(3.6)", "nan", "3e999", "0b10", " 3.5 ",
         "0X9a", "( 0o21 )", "(-0x010)", "1,000", "1,23", "v", "", "   "],
        ["1", "2", "1,234", "+05.1", "1,000,000.00", "6.2", "1.0", "-3.9", "  +0.05 ", "-0", ""],
        ["$3,500", "£2.00", "$+1.2", "-¥ 0.02", "(-$2)", " 1 ₽", "₩0", "(-₹1)", "+2¢", ""],
        ["+3%", "0.1 %", "5%", "1,234%", "200.0  %", " 10% ", "-0.2%", "  "],
        ["2023-01-21", "2024-10-21", "1900-01-01", "2024-02-29", "2024-03-01", "0001-01-01", ""],
        ["21/04/23", "23.03.21", "4-6-70", "5/8/69", "22/3/1971", "29/2/2000", "31/12/1900", ""],
        ["3:00am", "3:00pm", "00:00:00", "00:01", "1:00", "2:32:30 am", "23:59", "6:00PM", ""],
        ["2023-04-12T0:12", "2023-04-12T00:14Z", "2023-04-12 13:59:59", "2023-04-11T01:00:00Z", ""],
        ["ﬃ", "fFİ", "ffi", "İ", "i̇", "₁", "\u0085", "\u2028", " \u2029 ", "ω", "Ω", "ẞ", "ß",
         "ss", "ſea", "S", "ſ", "µ", "μ", "µg", "ᾀ", "ᾈ", "á", "é", "á", "中", "ﬁ", "ABC", "", "🙂"],
    ]
    for _ in range(n):
        column = rng.choices(rng.choice(kinds), k=rng.randint(2, 17))
        if rng.randrange(5) == 0:
            column.extend(rng.sample(rng.choice(kinds), 2))
        text = "heading\tid\n" + "\n".join(f"{v}\t{i}" for i, v in enumerate(column))
        yield "\t", text, ["down", "sort", "sort", "undo", "redo", "ctrl-end", "copy"]


def corpus(n):
    rng = random.Random(261213)
    yield from (("\t" if "\t" in body else ",", body, keys) for body, keys in CASES)
    for column in [
        ["1,000","500","2,500","50"], ["$100","$1,000","","$50","($4.50)","£0"],
        ["50%","5%","12.5%"], ["2024-01-15","2023-12-01","2024-02-01"],
        ["15/01/2024","01/12/2023","01/02/2024"], ["01/13/2024","12/01/2023","02/01/2024"],
        ["1.1.69","02.02.70","22.12.01"], ["2:30 PM","9:00 AM","11:59 PM","12:00 am"],
        ["2024-02-29 11:31","2024-02-29T9:01:59Z","2024-01-15T23:59:34"],
        ["31/01/2024","12/02/2025","29/02/2023"], ["9,999","12,345","1,23"],
        ["Strasse","straße","ABC","ß","S","ος","ΟΣ","ẞ","İ","ı"],
        [".5", "1", "B", "10", "-.5", "1.", "1.e3", "+2"],
        ["(3)", "- 2", "0x10", "1e-1", "0O11", "( -5.5 )", "+2", "0.", "text"],
        ["+30", "+2", "-1", "+0.4"],
        ["ﬃ", "ﬁ", "FFI", "Flame", "ſea", "trail", "µ", "μ", "Ω", "Ω", "ﬂower"],
        ["2","2.0","", "10","B","b","2"," "],
    ]:
        text = "heading\tid\n" + "\n".join(f"{x}\t{i}" for i,x in enumerate(column))
        yield "\t",text,["down","sort","sort","undo","redo","ctrl-end","copy"]
    for _ in range(n):
        yield random_case(rng)


def source_difference(action, a, b, previous, current):
    """Classify only independently verified preservation differences.

    Stop that session at the first such difference. Later states after
    different inputs are not counted as matches or as new failures.
    """
    fields = mismatches(a,b)
    if action not in ("backspace", "esc", "undo") or fields not in (["cells"], ["dirty","cells"]):
        return None
    if current not in previous:
        return None
    # Cancelling an edit in a virtual column restores the original bytes
    # in Rust. Haskell materialises the missing fields as empty strings.
    left = a.split("|")[3:]
    right = b.split("|")[3:]
    if len(left) != len(right):
        return None
    changed = [(h,r) for h,r in zip(left,right) if h != r]
    if len(changed) == 1:
        h,r = changed[0]
        if len(h) > len(r) and h == r + ";" * (len(h) - len(r)):
            return "short row restored exactly"
    return None


def main():
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sessions", nargs="?", type=int, default=200)
    parser.add_argument("--sorts", type=int, default=0, help="extra shuffled column sorts")
    parser.add_argument("--strict", action="store_true",
                        help="also fail on the documented byte-preservation differences")
    opts = parser.parse_args()
    cases = list(corpus(opts.sessions))
    cases.extend(sort_cases(opts.sorts))
    matched = 0
    errors = Counter()
    preserved = Counter()
    for start in range(0, len(cases), 64):
        batch = cases[start:start+64]
        hs, rs, source = check(batch)
        offset = 0
        for case in batch:
            sep, text, actions = case
            for step in range(len(actions)+1):
                i = offset + step
                a, b = hs[i], rs[i]
                if a == b:
                    matched += 1
                    continue
                key = actions[step-1] if step else "open"
                reason = source_difference(key, a, b, source[offset:i], source[i])
                if reason:
                    preserved[reason] += 1
                    if not opts.strict:
                        break
                diff = mismatches(a,b)
                if not errors:
                    Path("target/table-divergence.keys").write_text(
                        "\n".join(list(line(case))[:step+1])+"\n")
                if sum(errors.values()) < 6:
                    print(repr(text), actions[:step], diff)
                    print("Haskell", a[:170], "\nRust   ", b[:170])
                errors[(key, tuple(diff))] += 1
                break
            offset += len(actions)+1
    print(f"Matched {matched:,} table states in {len(cases):,} CSV/TSV sessions")
    for reason, count in preserved.items():
        print(f"  {count} sessions stopped at a verified difference ({reason})")
    if errors:
        print("First differences", errors.most_common(12))
        sys.exit(f"{sum(errors.values())}/{len(cases)} table sessions diverged")


if __name__ == "__main__":
    main()
