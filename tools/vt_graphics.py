"""Compare panel pictures, placements, replies and terminal text to CMeDit."""
from base64 import b64encode
from pathlib import Path
import os
import random
import sys
import zlib
from vt_parity import verify

REF = Path(os.environ.get("REFERENCE","../cmedit-haskell"))
ESC = b"\x1b"
ST = ESC + b"\\"
CSI = ESC + b"["


def kitty(header, data=b""):
    return ESC+b"_G"+header+b";"+b64encode(data)+ST


def cases(count):
    rng = random.Random(0xC052)
    fixture = REF/"test/data/sixel"
    yield (12,40,(fixture/"pal.six").read_bytes())
    yield (12,40,kitty(b"a=T,i=8,f=100",(fixture/"pal.png").read_bytes()))
    yield (12,40,kitty(b"a=T,i=8,f=100,o=z",zlib.compress((fixture/"pal.png").read_bytes())))
    for medium in [b"f",b"t",b"s",b"d"]:
        yield 6,24,kitty(b"a=q,i=17,s=1,v=1,t="+medium,b"RGBA")
    for fmt in [24,32]:
        data = rng.randbytes(11*13*(fmt//8))
        header = b"a=T,f=%d,s=11,v=13,I=70,p=9" % fmt
        yield 8,22,kitty(header+b",o=z",zlib.compress(data))
        for cut in (1,3,5,7,31,32,33,len(data)):
            yield 8,22,kitty(header+b",m=1",data[:cut])+kitty(b"m=0",data[cut:])
    for hue in range(0,361,12):
        yield 6,20,ESC+b'P0;1q"1;1;12;8#1;1;%d;50;100!7~$#2!8?~-!3@'%hue+ST
    for cmd in (b"?2;1S",b"?1;1S",b"14t",b"16t",b"18t",b"c",b"?1016$p",
                b"?80h\x1b[?80$p",b"?8452$p",b">q",b"?u",b">29u\x1b[?u"):
        yield 9,41,CSI+cmd
    for n in range(count):
        h,w = rng.randrange(4,14),rng.randrange(9,34)
        chunks = []
        for _ in range(32):
            op = rng.randrange(21)
            if op < 3:
                # Sparse input makes the hash sensitive to alpha, palette
                # redefinition and raster size without large wire fixtures.
                a,b,c = (rng.randrange(110) for _ in range(3))
                six = b'P0;%dq"1;1;%d;%d#3;2;%d;%d;%d!12~$#2!18A-!9@' % (
                    op%2,rng.randrange(1,40),rng.randrange(1,50),a,b,c)
                chunks.append(ESC+six+ST)
            elif op < 6:
                data = rng.randbytes(12)
                cmd = b"a=T,i=%d,s=3,v=1,c=%d,r=%d,C=%d,z=%d" % (
                    rng.randrange(6),rng.randrange(8),rng.randrange(12),
                    rng.randrange(2),rng.randrange(-3,5))
                chunks.append(kitty(cmd,data))
            elif op == 6:
                chunks.append(kitty(b"a=p,i=%d,p=%d,x=%d,c=%d" % (
                    rng.randrange(1,6),rng.randrange(4),rng.randrange(4),rng.randrange(9))))
            elif op == 7:
                delete = rng.choice(b"aincpqxyzrAINCPQXYZR")
                chunks.append(kitty(b"a=d,d=%c,i=%d,x=1,y=3,z=1"%(delete,rng.randrange(6))))
            elif op == 8:
                chunks.append(CSI+b"%d;%dH"%(rng.randrange(1,h+1),rng.randrange(1,w+1)))
            elif op == 9:
                chunks.append(CSI+b"%d;%dr"%(rng.randrange(1,h-1),h-1))
            elif op == 10:
                chunks.append(b"\r\n" * rng.randrange(1,10))
            elif op < 17:
                chunks.append(CSI+rng.choice([b"1S",b"3S",b"2T",b"2L",b"M",b"2P",b"H",b"K",
                    b"2K",b"3X",b"1J",b"J",b"2J",b"3J",b"?1049h",b"?1049l",b"r",b"?80h",
                    b"?80l",b"?8452h",b"?8452l",b"6n",b"5n",b"?u",b">29u",b"<u"]))
            else:
                chunks.append(rng.choice([b"abc",b"\r",b"\n",b"hello",b"\x1bM",b" "]))
        yield h,w,b"".join(chunks)


if __name__=="__main__":
    verify(list(cases(int(sys.argv[1]) if len(sys.argv)>1 else 300)), graphics=True)
