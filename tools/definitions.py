"""Extract the pure declaration examples from CMeDit's Spec.hs."""
from pathlib import Path
import re
import os
spec = (Path(os.environ.get("REFERENCE","../cmedit-haskell"))/"test/Spec.hs").read_text()
ext={"Python":"py","Sql":"sql","Js":"js","Haskell":"hs","Shell":"sh","Go":"go","Ruby":"rb","Php":"php"}
rows=[]
for label,lang,name,line,col in re.findall(r'checkEq "([^"]+)"\s+\(defs L(\w+) "([^"]*)" "([^"]*)"\) \[(?:\((\d+),\d+\))?\]',spec):
    rows.append("\t".join([label,ext[lang],name,line,col or "-"]))
assert len(rows)>=24
Path("tests/fixtures/definitions.tsv").write_text("\n".join(rows)+"\n")
print("Imported",len(rows),"declaration checks")
