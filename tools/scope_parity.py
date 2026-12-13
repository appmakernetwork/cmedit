"""Reproduce Cmedit.Search path decisions, including user and default exclusions."""
from pathlib import Path
import random
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def cases(n):
    for pat,path in [
        ("*.hs","src/Main.HS"), ("src/**/*.hs","src/A.hs"),
        ("src/**/*.hs", "Src/Util/λ.hs"),("a/**/b","a/xb"),
        ("a**/b","ab"), ("a***/b","a/b"), ("**/***/b","b"),
        ("**/m?in.hs","Main.hs"),("**.JS","/web/libs/A.js"),
        ("**/a?b","A/b"), ("/foo/bar","foo/bar"), ("foo/bar","/FOO/bar"),
        ("**/i.txt","İ.TXT"), ("**/?.txt","İ.TXT"), ("a?c","a/b/c"),
        ("**/foo*", "q/foo.txt"), ("a**/b","a/b"), ("a**/b","a/x/b"),
        ("a**/b","a/xb"),("a/B","/A/b"),("a/**/**/b","a/b"),
        ("*.hs","vendor/module.hs"),("*","top/.cache/data"), ("","a"),
        ("?","𐐀"),("a/*/b","a/o/b"),("**/a/**/b","a/b"),
    ]:
        yield pat,pat,"",path
    for path in ["build","BUILD/data","src/dist/.env","out/file","src/.hidden/dev.py",
                 ".config/work","src/main.PY","src/lib/a.hs","a.BIN","hello", "vendor/test.py"]:
        for include,exclude in [
            ("",""), ("*.hs\n*.py","!build/**"), ("*.py,!vendor/**",""),
            ("!vendor/**", ""), ("src/**/*","**/test.py"), ("!", "tmp\n*.bin"),
        ]:
            yield "**", include, exclude, path
    for ext in ("png jpg jpeg gif bmp ico webp jxl tiff heic mp3 mp4 m4a aac avi mkv mov webm ogg flac wav "
                "woff woff2 ttf otf eot zip gz tgz xz bz2 zst 7z rar tar jar war deb rpm dmg iso img "
                "so o a dylib dll exe obj class pyc pyo wasm pdf sqlite sqlite3 hi rlib docx xlsx epub odt ods "
                "rtf py sh html bin csv md").split():
        for file in ["x."+ext, "x."+ext.upper(), "."+ext]:
            yield "*."+ext, "", "", file
    rng = random.Random(731890)
    segments = ["a","b","é","β","İ","λ","中","x","abc","x_y","δ","A","foo",
                ".cache","build","dist","target","vendor","public","src","B","OUT","subdir"]
    tokens = ["*","**","***","****","?","?*","*?","a**","b**","ab*","x","a","b","É",".*","src","?A","İ","i"]
    for _ in range(n):
        dirs = rng.choices(segments,k=rng.randrange(4))
        file = rng.choice(segments)+rng.choice(["", "", ".HS", ".hs",".js",".JPG",".py",".TXT"])
        path = "/".join([*dirs,file])
        patterns = [
            "/".join(rng.choices(tokens,k=rng.randrange(1,5))),
            ("**/" if rng.getrandbits(1) else "")+"*"+rng.choice(["",".hs",".js",".txt",".py"]),
            path, "*/"+file, ("/" if rng.getrandbits(1) else "")+file,
            "".join(rng.choices(["a","b","*","?","/"],k=rng.randrange(1,12))),
        ]
        if rng.random()<.3:
            patterns.append("/".join([*dirs[:1],rng.choice(["***","a**","**"]),file]))
        pat = rng.choice(patterns)
        incl = rng.choice(["",pat,"!"+pat,pat+", !**/b.*", " *.py\n "+pat+" ", "**"])
        excl = rng.choice(["", "", pat, "*.py, "+pat, "tmp\n*.HS", "*.bin"])
        yield pat,incl,excl,path


def main():
    rows=list(cases(int(sys.argv[1]) if len(sys.argv)>1 else 2000))
    wire="".join("\t".join(r).replace("\n","\x1e")+"\n" for r in rows).encode()
    ref=subprocess.check_output([ROOT/"target/hs-oracle","scope"],input=wire).splitlines()
    rust=ROOT/"target/release/examples/scope_trace" if len(sys.argv)<3 else sys.argv[2]
    got=subprocess.check_output([rust],input=wire).splitlines()
    assert len(ref)==len(got)==len(rows)
    bad=[(r,a,b) for r,a,b in zip(rows,ref,got) if a!=b]
    for i,label in enumerate(["glob","file scope","directory pruning","binary exclusion"]):
        diff=[x for x in bad if x[1][i]!=x[2][i]]
        if diff:
            print(label,len(diff),diff[:3])
    print(f"Search scope: {len(rows)-len(bad):,}/{len(rows):,} cases matched on all four decisions")
    if bad:
        sys.exit(1)


if __name__=="__main__":
    main()
