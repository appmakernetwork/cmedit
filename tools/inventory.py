"""Record the upstream code and test inputs. Run with make inventory."""
from pathlib import Path
from hashlib import sha256
import os
import re
import subprocess

root = Path(os.environ.get("REFERENCE", "../cmedit-haskell")).resolve()
commit = subprocess.check_output(
    ["git", "-C", root, "rev-parse", "HEAD"], text=True).strip()
out = Path("docs/parity")
out.mkdir(exist_ok=True, parents=True)
(out / "reference.txt").write_text(commit + "\n")
with (out / "inventory.tsv").open("w") as manifest, (out / "checks.tsv").open("w") as tests:
    print("source\tlines\tsha256\timports", file=manifest)
    print("source\tline\tlabel", file=tests)
    for folder in ["app", "src", "platform", "cbits", "test"]:
        for path in sorted((root / folder).rglob("*")):
            if path.suffix not in (".hs", ".c", ".h"):
                continue
            src = path.relative_to(root)
            data = path.read_bytes()
            text = data.decode()
            deps = sorted(set(re.findall(r"^import\s+(?:qualified\s+)?Cmedit\.(\w+)", text, re.M)))
            print(src, len(text.splitlines()), sha256(data).hexdigest(), ",".join(deps), sep="\t", file=manifest)
            if folder == "test":
                for i, line in enumerate(text.splitlines(), 1):
                    m = re.match(r'\s*(?:check|checkEq)\s+"((?:[^"\\]|\\.)*)"', line)
                    if m:
                        print(src, i, m[1], sep="\t", file=tests)
