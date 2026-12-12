"""Compare generated images with Pillow. No external decoder in the editor."""
from io import BytesIO
from pathlib import Path
import random
import struct
import subprocess
import zlib
from PIL import Image

decoder = Path("target/release/examples/raster")
total = 0
def decode(data):
    p = subprocess.run([decoder],input=data,capture_output=True,timeout=5)
    assert p.returncode == 0,p.stderr
    size,data=p.stdout.split(b"\n",1)
    return Image.frombytes("RGBA",tuple(map(int,size.split())),data)

def check(data,label):
    global total
    got=decode(data)
    with Image.open(BytesIO(data)) as source:
        want=source.convert("RGBA")
    assert got.size==want.size and got.tobytes()==want.tobytes(),label
    total+=1

def encoded(img,fmt,**params):
    out=BytesIO()
    img.save(out,fmt,**params)
    return out.getvalue()

def adam7(img):
    """Build interlaced RGB data including tiny images with empty passes."""
    w,h=img.size
    def chunk(kind,data):
        return struct.pack(">I",len(data))+kind+data+struct.pack(">I",zlib.crc32(kind+data))
    data=bytearray()
    for x,y,dx,dy in [(0,0,8,8),(4,0,8,8),(0,4,4,8),(2,0,4,4),(0,2,2,4),(1,0,2,2),(0,1,1,2)]:
        if x>=w: continue
        for j in range(y,h,dy):
            data.append(0)
            for i in range(x,w,dx):
                data.extend(img.getpixel((i,j)))
    return (b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",w,h,8,2,0,0,1))+
            chunk(b"IDAT",zlib.compress(data))+chunk(b"IEND",b""))

rng=random.Random(43521)
for size in [(1,1),(3,2),(17,41),(256,139)]:
    img=Image.frombytes("RGBA",size,rng.randbytes(size[0]*size[1]*4))
    for mode in ["RGBA","RGB","L","LA","P","1"]:
        check(encoded(img.convert(mode),"PNG"),("PNG",mode,size))
    rgb=img.convert("RGB")
    check(adam7(rgb),("Adam7",size))
    for bits in [1,2,4,8]:
        pal=rgb.quantize(colors=1<<bits)
        check(encoded(pal,"PNG",bits=bits,transparency=0),("palette",bits,size))
    for mode in ["RGB","L","P"]:
        check(encoded(rgb.convert(mode),"BMP"),("BMP",mode,size))
    for mode in ["RGB","L","1"]:
        check(encoded(rgb.convert(mode),"PPM"),("PNM",mode,size))
    for interlace in [True,False]:
        check(encoded(rgb,"GIF",interlace=interlace,transparency=0),("GIF",interlace,size))

print(f"{total} lossless RGBA comparisons passed")
for fmt in ["PNG","BMP","GIF","PPM"]:
    b=encoded(rgb,fmt)
    for end in [0,2,7,13,25,35,len(b)//2]:
        p=subprocess.run([decoder],input=b[:end],capture_output=True,timeout=5)
        assert p.returncode==1 and b"panicked" not in p.stderr, (fmt,end,p.stderr)
print("28 truncated inputs refused")

from PIL import ImageOps
count=0
for size in [(1,1),(2,9),(3,17),(7,8),(13,5),(16,16),(17,19),(137,109)]:
    rgb=Image.frombytes("RGB",size,rng.randbytes(size[0]*size[1]*3))
    for mode,sub in [("L",0),("RGB",0),("RGB",1),("RGB",2),("CMYK",0)]:
        for progressive in [True,False]:
            data=encoded(rgb.convert(mode),"JPEG",subsampling=sub,progressive=progressive,quality=87)
            check(data,("JPEG",size,mode,sub,progressive))
            count+=1
for angle in range(1,9):
    exif=Image.Exif()
    exif[274]=angle
    data=encoded(rgb,"JPEG",exif=exif,restart_marker_blocks=3)
    got=decode(data)
    expected=ImageOps.exif_transpose(Image.open(BytesIO(data))).convert("RGBA")
    assert expected.size==got.size and expected.tobytes()==got.tobytes(),angle
    count+=1
print(f"{count} JPEG RGBA comparisons passed")
