"""Generated, disposable document fixtures. No office suite required."""
import zlib
from pathlib import Path
import subprocess
import tempfile
import unittest
from zipfile import ZipFile, ZIP_DEFLATED

from pty_session import BINARY, Session

class Formats(unittest.TestCase):
    def setUp(self):
        temp=tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home=Path(temp.name)

    def archive(self,name,files):
        path=self.home/name
        with ZipFile(path,"w",ZIP_DEFLATED) as z:
            for key,value in files.items():
                z.writestr(key,value)
        return path

    def convert(self,path,*args):
        p=subprocess.run([BINARY,"--convert",*args,str(path)],capture_output=True,check=True)
        return p.stdout.decode()

    def test_zip_listing_and_inflate(self):
        paragraphs=[f"Line {i:04}: café &amp; tea" for i in range(2000)]
        doc="<w:document><w:body>"+"".join(f"<w:p><w:r><w:t>{p}</w:t></w:r></w:p>" for p in paragraphs)+"</w:body></w:document>"
        path=self.archive("test.docx",{"word/document.xml":doc})
        self.assertEqual(self.convert(path), "".join(f"Line {i:04}: café & tea\n" for i in range(2000)))
        listing=self.archive("a.jar",{"dir/你好.txt":"hello","file2":"abc"})
        self.assertIn("dir/你好.txt",self.convert(listing))
        self.assertIn("file2",self.convert(listing))

    def test_odt_and_ods(self):
        doc=self.archive("note.odt",{"mimetype":"application/vnd.oasis.opendocument.text",
            "content.xml":"<body><text:p>First</text:p><text:p>Second &amp; final</text:p></body>"})
        self.assertEqual(self.convert(doc),"First\nSecond & final\n")
        sheet=self.archive("book.ods",{"mimetype":"application/vnd.oasis.opendocument.spreadsheet",
            "content.xml":"<table><table-row><table-cell><p>a,b</p></table-cell><table-cell value='42'/></table-row></table>"})
        self.assertEqual(self.convert(sheet),'"a,b",42\n')

    def test_xlsx_export_and_navigation(self):
        book=self.archive("book.xlsx",{
          "xl/workbook.xml":'<workbook><sheets><sheet name="One" r:id="r1"/><sheet name="Two" r:id="r2"/></sheets></workbook>',
          "xl/_rels/workbook.xml.rels":'<Relationships><Relationship Id="r2" Target="worksheets/foo.xml"/></Relationships>',
          "xl/sharedStrings.xml":'<sst><si><t>One, two</t></si></sst>',
          "xl/worksheets/sheet1.xml":'<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>5</v></c></row>',
          "xl/worksheets/foo.xml":'<row><c r="A1" t="inlineStr"><is><t>Second</t></is></c></row>'})
        self.assertEqual(self.convert(book),'"One, two",5\n')
        self.assertEqual(self.convert(book,"--sheet","2"),"Second\n")
        old=book.read_bytes()
        s=Session(str(self.home),[book.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("Sheet 1 of 2",2),s.screen.text())
        s.send(b"]")
        self.assertTrue(s.wait_screen("Second",2),s.screen.text())
        s.send(b"oops\x13")
        self.assertTrue(s.until(lambda:"read-only" in s.screen.text().lower(),2),s.screen.text())
        s.send(b"\x1b[115;6u")
        self.assertTrue(s.wait_screen("Export As",2))
        s.send(b"copy.csv\r")
        self.assertTrue(s.wait_screen("Exported",2),s.screen.text())
        self.assertEqual((self.home/"copy.csv").read_text(),"Second\n")
        self.assertEqual(book.read_bytes(),old)
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(2))

    def test_readers_preserve_place(self):
        lines=[f"Line {i:04}" for i in range(150)]
        doc="<w:body>"+"".join(f"<w:p><w:t>{p}</w:t></w:p>" for p in lines)+"</w:body>"
        self.archive("file.docx",{"word/document.xml":doc})
        self.archive("file.epub",{
            "META-INF/container.xml":'<rootfile full-path="book/book.opf"/>',
            "book/book.opf":'<item id="a" href="text/p.xhtml"/><itemref idref="a"/>',
            "book/text/p.xhtml":"<html><body>"+"".join(f"<p>{s}</p>" for s in lines)+"</body></html>"})
        (self.home/"file.rtf").write_text(r"{\rtf1\ansi "+r"\par ".join(lines)+"}")
        for name in ["file.docx","file.rtf","file.epub"]:
            self.assertEqual(self.convert(self.home/name),"\n".join(lines)+"\n")
            for attempt in range(2):
                s=Session(str(self.home),[name])
                try:
                    if attempt==0:
                        self.assertTrue(s.wait_screen("Line 0000",2),s.screen.text())
                        s.send(b"\x1b[6~")
                        self.assertTrue(s.wait_screen("Ln 38 of",2),s.screen.text())
                        s.send(b"\x1bOQ\x1b[6~")
                    self.assertTrue(s.wait_screen("Ln 75 of",2),name+s.screen.text())
                    if attempt==1:
                        s.send(b"\x1b[1;2Q")
                        self.assertTrue(s.wait_screen("Ln 38 of",2),s.screen.text())
                    s.send(b"\x11")
                    self.assertTrue(s.wait_exit(2))
                finally:
                    s.close()

    def test_flate_pdf_and_encryption_refusal(self):
        stream=zlib.compress(b"BT (A compressed text stream.) Tj ET")
        data=(b"%%PDF-1.5\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n"
              b"2 0 obj <</Type/Pages/Kids [3 0 R]>> endobj\n"
              b"3 0 obj <</Type/Page/Contents 4 0 R>> endobj\n"
              b"4 0 obj <</Length %d /Filter/FlateDecode>>stream\n"%len(stream)+
              stream+b"\nendstream endobj\n%%EOF")
        path=self.home/"book.pdf"
        path.write_bytes(data)
        self.assertEqual(self.convert(path),"A compressed text stream.\n")
        path.write_bytes(data+b"\ntrailer <</Encrypt 8 0 R>>")
        result=subprocess.run([BINARY,str(path)],capture_output=True)
        self.assertNotEqual(result.returncode,0)
        self.assertIn(b"Encrypted PDF",result.stderr)

    def test_graphics_negotiation_and_payload(self):
        from PIL import Image
        import base64, re
        p=self.home/"colours.png"
        src=Image.new("RGBA",(80,32),(31,72,242,245))
        src.putpixel((7,11),(250,0,100,255))
        src.save(p)
        s=Session(str(self.home),[p.name],rows=16,cols=80)
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("IMAGE/colour",2))
        self.assertNotIn(b"\x1b_Ga=T",s.received)
        s.send(b"\x1b_Gi=31;ERROR\x1b\\\x1b[6;16;8t\x1b[?62;22c1")
        self.assertTrue(s.wait_screen("1:1",2))
        self.assertNotIn(b"\x1b_Ga=T",s.received)
        s.send(b"\x1b_Gi=31;OK\x1b\\")
        self.assertTrue(s.until(lambda:b"\x1b_Gm=0;" in s.received and s.received.endswith(b"\x1b[?2026l"),2))
        chunks=re.findall(rb"\x1b_G(?:a=T,[^;]*)?m=\d;([A-Za-z0-9+/=]+)\x1b\\",s.received)
        self.assertEqual(base64.b64decode(b"".join(chunks)),src.tobytes())
        self.assertTrue(all(len(c)<=4096 for c in chunks))
        s.send(b"\x1b[<0;2;16M\x1b[<0;2;16m")
        self.assertTrue(s.wait_screen("IMAGE/ASCII",2))
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(2))

    def test_cell_image_is_read_only_and_export_can_be_cancelled(self):
        from PIL import Image
        p=self.home/"photo.bin"
        Image.new("RGB",(41,201),"#8050ab").save(p,"JPEG",progressive=True)
        original=p.read_bytes()
        s=Session(str(self.home),[p.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("41×201 JPEG",2))
        self.assertTrue(s.screen.has("Viewing image  JPEG 41x201"))
        self.assertTrue(s.screen.has("▀"))
        s.send(b"w")
        self.assertTrue(s.wait_screen("Width",2))
        s.send(b"\x1b[6~\x1b[1;2F\x13\x1b[115;6u\x1b[200~abcdef\x1b[201~")
        self.assertTrue(s.wait_screen("Read-only image",2))
        self.assertTrue(s.wait_screen("Save Picture As",2))
        self.assertFalse(s.screen.has("Edit Image"))
        s.send(b"\x1b")
        self.assertTrue(s.until(lambda:not s.screen.has("Save Picture As"),2))
        self.assertEqual(list(self.home.glob("*.png")),[])
        s.send(b"\x11")
        self.assertTrue(s.wait_exit() and s.status==0)
        self.assertEqual(p.read_bytes(),original)
        proc=subprocess.run([BINARY,"--convert",str(p)],capture_output=True)
        self.assertNotEqual(proc.returncode,0)
        self.assertEqual(proc.stdout,b"")

    def test_animated_gif_on_cells_sixel_and_kitty(self):
        import base64
        import re
        from PIL import Image

        path = self.home / "animated.bin"
        frames = [Image.new("RGB", (48, 32), rgb)
                  for rgb in ("red", "lime", "blue")]
        frames[0].save(path, format="GIF", save_all=True, append_images=frames[1:],
                       duration=[120, 160, 100], loop=0, optimize=False)
        original = path.read_bytes()
        geom = b"\x1b[6;16;8t"
        kitty = geom + b"\x1b_Gi=31;OK\x1b\\"
        modes = {"cells": b"", "sixel": geom + b"\x1b[?62;4;22c",
                 "swap": b"\x1bP>|ghostty 1.2\x1b\\" + kitty,
                 "native": b"\x1bP>|kitty(0.40.0)\x1b\\" + kitty}
        for mode, reply in modes.items():
            with self.subTest(mode=mode):
                s = Session(str(self.home), [path.name], rows=19, cols=83)
                try:
                    self.assertTrue(s.wait_screen("48×32 GIF", 3), s.screen.text())
                    self.assertNotIn(b"\x1b_Ga=", s.received)
                    s.received.clear()
                    if reply:
                        s.send(reply)
                    if mode == "cells":
                        self.assertTrue(s.until(lambda: all(
                            b"38;5;" + str(code).encode() in s.received
                            for code in (196, 46, 21)), 2), s.received[:250])
                        self.assertNotIn(b"\x1b_Ga=", s.received)
                        s.send(b"a")
                        self.assertTrue(s.wait_screen("IMAGE/ASCII", 2))
                        s.received.clear()
                        self.assertTrue(s.until(lambda: s.received.count(b"\x1b[?2026l") >= 3, 2))
                    elif mode == "sixel":
                        self.assertTrue(s.until(lambda: s.received.count(b"\x1bP0;1;0q") >= 4, 2))
                        for colour in (b"100;0;0", b"0;100;0", b"0;0;100"):
                            self.assertIn(colour, s.received)
                    elif mode == "native":
                        self.assertTrue(s.until(lambda: b"Ga=a,i=1,q=2,s=3,v=1" in s.received, 2))
                        self.assertIn(b"Ga=a,i=1,q=2,r=1,z=120", s.received)
                        self.assertIn(b"s=48,v=32,z=160", s.received)
                        self.assertIn(b"s=48,v=32,z=100", s.received)
                        self.assertEqual(s.received.count(b"Ga=f,i=1,"), 2)
                        self.assertEqual(s.received.count(b"Ga=f,q=2,m=0;"), 2)
                        payload = re.findall(rb"\x1b_G[^;]*?m=\d;([A-Za-z0-9+/=]+)\x1b\\", s.received)
                        pixels = b"".join(base64.b64decode(b) for b in payload)
                        self.assertEqual(pixels, b"".join(im.convert("RGBA").tobytes() for im in frames))
                        s.received.clear()
                        s.pump(0.4)
                        self.assertNotIn(b"\x1b_Ga=", s.received)
                    else:
                        swap = b"Ga=d,d=i,q=2,i="
                        self.assertTrue(s.until(lambda: s.received.count(swap) >= 3, 2))
                        self.assertEqual(s.received.count(b"Ga=t,f=32,"), 3)
                        self.assertNotIn(b"Ga=f,", s.received)
                        self.assertNotIn(b"Ga=a,", s.received)
                        for i in range(1, 4):
                            self.assertIn(f"Ga=p,q=2,i={i},C=1,".encode(), s.received)
                        s.received.clear()
                        s.send(b"e")
                        self.assertTrue(s.until(lambda: b"Ga=T," in s.received, 2), s.screen.text())
                        s.received.clear()
                        s.pump(0.4)
                        self.assertNotIn(swap, s.received)
                        s.send(b"\x1b")
                        self.assertTrue(s.until(lambda: swap in s.received, 2), s.screen.text())
                    s.send(b"\x11")
                    self.assertTrue(s.wait_exit(3) and s.status == 0)
                    self.assertEqual(path.read_bytes(), original)
                finally:
                    s.close()


    def test_webp_magic_and_export(self):
        from PIL import Image

        for lossless in (False, True):
            with self.subTest(lossless=lossless):
                path = self.home / f"sample-{lossless}.bin"
                src = Image.new("RGBA", (53, 37), (17, 93, 217, 198))
                src.putpixel((18, 20), (222, 0, 80, 123))
                src.save(path, "WEBP", lossless=lossless)
                data = path.read_bytes()
                s = Session(str(self.home), [path.name])
                try:
                    self.assertTrue(s.wait_screen("53×37 WebP", 3), s.screen.text())
                    self.assertTrue(s.screen.has("IMAGE/colour"))
                    s.send(b"a")
                    self.assertTrue(s.wait_screen("IMAGE/ASCII", 2), s.screen.text())
                    s.send(b"\x1b[115;6u")
                    self.assertTrue(s.wait_screen("Save Picture As", 2), s.screen.text())
                    s.send(b"\r")
                    dest = path.with_name(path.stem + "-copy.png")
                    self.assertTrue(s.until(dest.is_file, 3), s.screen.text())
                    with Image.open(dest) as saved, Image.open(path) as original:
                        self.assertEqual(saved.convert("RGBA").tobytes(),
                                         original.convert("RGBA").tobytes())
                    s.send(b"\x11")
                    self.assertTrue(s.wait_exit(3) and s.status == 0)
                    self.assertEqual(path.read_bytes(), data)
                finally:
                    s.close()

    def test_jpeg_xl_kitty_and_png(self):
        import base64
        import re
        from PIL import Image

        path = self.home / "surprise.dat"
        data = Path("tests/fixtures/images/JxlLossless.jxl").read_bytes()
        path.write_bytes(data)
        rgba = bytes(channel for y in range(4) for x in range(4)
                     for channel in (x*60, y*60, x*y*17, 255-(x+y)*20))
        s = Session(str(self.home), [path.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("4×4 JPEG XL", 3), s.screen.text())
        self.assertTrue(s.screen.has("IMAGE/colour"))
        s.send(b"\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t\x1b[?62;22c1")
        self.assertTrue(s.wait_screen("1:1", 2))
        frame = re.compile(rb"\x1b_Ga=T,f=32,[^;]+s=8,v=16,[^;]+;([A-Za-z0-9+/=]+)\x1b\\")
        self.assertTrue(s.until(lambda: frame.search(s.received), 2), s.screen.text())
        # Kitty placements span at least one complete 8x16 terminal cell.
        cell = Image.frombytes("RGBA", (4, 4), rgba).resize((8, 16), Image.Resampling.NEAREST)
        self.assertEqual(base64.b64decode(frame.search(s.received)[1]), cell.tobytes())
        s.send(b"\x1b[115;6u")
        self.assertTrue(s.wait_screen("Save Picture As", 2))
        s.send(b"\r")
        copy = self.home / "surprise-copy.png"
        self.assertTrue(s.until(copy.is_file, 3), s.screen.text())
        with Image.open(copy) as png:
            self.assertEqual(png.convert("RGBA").tobytes(), rgba)
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(3) and s.status == 0)
        self.assertEqual(path.read_bytes(), data)

    def test_rtf_toggle_and_preserve(self):
        rtf=self.home/"doc.rtf"
        rtf.write_text(r"{\rtf1\ansi \b Hello\b0  World\par }")
        original=rtf.read_bytes()
        s=Session(str(self.home),[rtf.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("Hello World",2))
        s.send(b"\x1bt")
        self.assertTrue(s.wait_screen(r"{\rtf1",2),s.screen.text())
        s.send(b"\x13\x11")
        self.assertTrue(s.wait_exit(2))
        self.assertEqual(rtf.read_bytes(),original)

if __name__=="__main__":
    unittest.main(verbosity=2)
