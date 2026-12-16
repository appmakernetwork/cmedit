"""Generated, disposable document fixtures. No office suite required."""
import signal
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

    def workspace_docs(self):
        self.archive("paper.DOCX",{"word/document.xml":
            "<w:body><w:p><w:t>intro</w:t></w:p><w:p><w:t>flint in word</w:t></w:p></w:body>"})
        self.archive("letter.odt",{"mimetype":"application/vnd.oasis.opendocument.text",
            "content.xml":"<body><text:p>heading</text:p><text:p>flint in odt</text:p></body>"})
        self.archive("grid.ods",{"mimetype":"application/vnd.oasis.opendocument.spreadsheet",
            "content.xml":"<table><table-row><table-cell value='1'/><table-cell><p>flint in ods</p></table-cell></table-row></table>"})
        self.archive("book.xlsx",{
            "xl/workbook.xml":'<sheets><sheet name="First"/><sheet name="Second"/></sheets>',
            "xl/worksheets/sheet1.xml":'<row><c><v>across</v></c><c><v>columns</v></c></row>',
            "xl/worksheets/sheet2.xml":'<row><c><v>several\nlines</v></c></row>'
                '<row><c r="C2"><v>flint in xlsx</v></c></row>'})
        self.archive("novel.epub",{
            "META-INF/container.xml":'<rootfile full-path="OEBPS/book.opf"/>',
            "OEBPS/book.opf":'<item id="one" href="one.xhtml"/><item id="two" href="two.xhtml"/>'
                              '<itemref idref="one"/><itemref idref="two"/>',
            "OEBPS/one.xhtml":"<body><p>first chapter</p></body>",
            "OEBPS/two.xhtml":"<body><p>second chapter</p><p>flint in epub</p></body>"})
        (self.home/"note.rtf").write_text(r"{\rtf1\ansi Intro\par flint in rtf}")
        def stream(n,text):
            body=zlib.compress(f"BT ({text}) Tj ET".encode())
            return (f"{n} 0 obj <</Length {len(body)} /Filter/FlateDecode>>stream\n".encode()
                    +body+b"\nendstream endobj\n")
        # Pad to exercise the background loader, without enlarging the content streams.
        (self.home/"pages.pdf").write_bytes(
            b"%PDF-1.5\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n"
            b"2 0 obj <</Type/Pages/Kids [3 0 R 4 0 R] /Count 2>> endobj\n"
            b"3 0 obj <</Type/Page/Contents 5 0 R>> endobj\n"
            b"4 0 obj <</Type/Page/Contents 6 0 R>> endobj\n"
            +stream(5,"other page")+stream(6,"flint in pdf")+b"\n% padding"*8200+b"\n%%EOF")
        self.archive("bad.docx",{"flint.txt":"flint in archive listing"})
        (self.home/"broken.pdf").write_text("plain flint text is not a PDF")
        return {p:p.read_bytes() for p in self.home.iterdir() if p.is_file()}

    def test_workspace_document_navigation_and_replace(self):
        docs=self.workspace_docs()
        text=self.home/"base.txt"
        text.write_text("flint in editable\n")
        s=Session(str(self.home),[text.name])
        self.addCleanup(s.close)
        def expect(value):
            self.assertTrue(s.wait_screen(value,4),f"{value!r} missing\n{s.screen.text()}")
        def click(value):
            lines=s.screen.text().split("\n")
            x,y=next((line.index(value)+1,i+1) for i,line in enumerate(lines) if value in line)
            s.send(f"\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m".encode())
        expect("flint in editable")
        s.send(b"\x1bOSflint\r")
        expect("1 result in 1 file")
        click("[Doc]")
        expect("8 results in 8 files")
        for snippet,address,arrival in [
            ("flint in xlsx","C2","Sheet 2 · C2"),
            ("flint in epub","ch.2","EPUB · ch.2"),
            ("flint in pdf","p.2","PDF · p.2"),
            ("flint in odt","¶2","ODT · ¶2"),
            ("flint in ods","B1","Sheet 1 · B1"),
            ("flint in word","¶2","DOCX · ¶2"),
            ("flint in rtf","¶2","RTF · ¶2"),
        ]:
            hit=next(line for line in s.screen.text().split("\n") if snippet in line)
            self.assertIn(address,hit)
            click(snippet)
            expect(arrival)
            expect(snippet)
            s.send(b"\x1b[18~")
            expect("8 results in 8 files")
        # Repeat with every reader open on a non-default unit.
        click("[Doc]")
        expect("1 result in 1 file")
        s.send(b"\x1bd")
        expect("8 results in 8 files")
        click("[⇅R]")
        expect("[Replace All]")
        s.send(b"\tgranite")
        click("[Replace All]")
        expect("7 documents skipped")
        self.assertEqual(text.read_text(),"flint in editable\n")
        s.send(b"\x1b1")
        expect("granite in editable")
        s.send(b"\x13")
        expect("Saved")
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(3),s.screen.text())
        self.assertEqual(text.read_text(),"granite in editable\n")
        for path,contents in docs.items():
            self.assertEqual(path.read_bytes(),contents,path.name)

    def test_workspace_cell_boundaries_and_document_only_replace(self):
        docs=self.workspace_docs()
        s=Session(str(self.home),[])
        self.addCleanup(s.close)
        def expect(value):
            self.assertTrue(s.wait_screen(value,4),f"{value!r} missing\n{s.screen.text()}")
        expect("Quit")
        s.send(b"\x1bOSacross columns\x1bd")
        expect("0 results in 0 files")
        s.send(b"\x1bOSseveral lines\r")
        expect("1 result in 1 file")
        expect("A1")
        s.send(b"\x1bh\x1br")
        expect("Nothing to replace (1 document skipped)")
        s.send(b"\x1b[B\x1b[13;5u")
        expect("Cannot replace in a document")
        s.send(b"\x1b")
        expect("Quit")
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(3),s.screen.text())
        for path,contents in docs.items():
            self.assertEqual(path.read_bytes(),contents)


    def test_reader_find_and_workspace_jump_cross_chapters(self):
        self.archive("volume.epub",{
            "META-INF/container.xml":'<rootfile full-path="book/book.opf"/>',
            "book/book.opf":'<item id="a" href="a.xhtml"/><item id="b" href="b.xhtml"/>'
                            '<itemref idref="a"/><itemref idref="b"/>',
            "book/a.xhtml":"<body><p>first comet</p><p>comet again</p></body>",
            "book/b.xhtml":"<body><p>last comet</p></body>"})
        s=Session(str(self.home),["volume.epub"])
        self.addCleanup(s.close)
        def expect(value):
            self.assertTrue(s.wait_screen(value,4),f"{value!r} missing\n{s.screen.text()}")
        expect("first comet")
        s.send(b"\x06comet")
        expect("3 matches")
        s.send(b"\r")
        expect("Match 1 of 3")
        s.send(b"\x1b[1;2R")
        expect("Match 3 of 3")
        expect("last comet")
        s.send(b"\x1bOR")
        expect("Match 1 of 3")
        expect("first comet")
        s.send(b"\x1bOS\x1bd")
        expect("3 results in 1 file")
        s.send(b"\x1b[B\x1b[F\r")
        expect("EPUB · ch.2")
        expect("last comet")
        s.send(b"\x1b[1;2R")
        expect("Match 2 of 3")
        expect("comet again")
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(3))

    def test_epub_continuous_drag_chapter_titles_and_encoded_paths(self):
        import base64
        path=self.archive("novel.epub",{
            "META-INF/container.xml":'<rootfile full-path="OPS/Book%20one.opf"/>',
            "OPS/Book one.opf":'<title>Book name</title><item id="a" href="text/one.xhtml"/>'
                '<item id="b" href="text/%C3%A9%202.xhtml#start"/>'
                '<item id="pic" href="image.jpg"/><item id="empty" href="cover.xhtml"/>'
                '<item id="missing" href="lost.html"/>'
                '<itemref idref="pic"/><itemref idref="empty"/><itemref idref="a"/>'
                '<itemref idref="missing"/><itemref idref="b"/>',
            "OPS/cover.xhtml":"<body><img src='cover.jpg'/></body>",
            "OPS/text/one.xhtml":"<html><head><title>Early days</title></head><body>"
                "<h2>First chapter</h2><p>café</p><p>Last words</p></body></html>",
            "OPS/text/é 2.xhtml":("<html><head><title>第二 part</title></head><body>"
                "<p>Begin here</p><ol><li>Point</li><li>Next</li></ol>"+
                "".join(f"<p>Detail {i}</p>" for i in range(14))+"</body></html>").encode("utf-16")})
        exported=("First chapter\n\ncafé\n\nLast words\n\nBegin here\n\n1. Point\n2. Next\n"+
                  "".join(f"Detail {i}\n\n" for i in range(14)))
        self.assertEqual(self.convert(path),exported)
        original=path.read_bytes()
        s=Session(str(self.home),[path.name],rows=14,cols=126)
        self.addCleanup(s.close)
        def expect(value):
            self.assertTrue(s.wait_screen(value,5),f"Expected {value!r}\n{s.screen.text()}")
        expect("1 chapter unreadable")
        expect("Ch 1/2")
        expect("Last words")
        expect("Begin here")
        s.send(b"\x1b[<0;6;6M\x1b[<32;6;8M\x1b[<0;6;8m\x03")
        clip=b"\x1b]52;c;"+base64.b64encode(b"words\n\nBegin")+b"\x07"
        self.assertTrue(s.until(lambda:clip in s.received,3),s.screen.text())
        s.send(b"n")
        expect("Ch 2/2")
        expect("第二 part")
        s.send(b"p")
        expect("Early days")
        s.send(b"\x07")
        expect("Go to Chapter")
        s.send(b"2\r")
        expect("Ch 2/2")
        s.send(b"\x1b[115;6u")
        expect("novel.txt")
        s.send(b"export.txt\r")
        expect("Exported")
        self.assertEqual((self.home/"export.txt").read_text(),exported)
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(3))
        self.assertEqual(path.read_bytes(),original)

    def test_utf16_office_members_and_odt_styles_in_terminal(self):
        doc="<w:body><w:p><w:r><w:t>DOCX 漢🍒</w:t></w:r></w:p></w:body>"
        self.assertEqual(self.convert(self.archive("word.docx",{
            "word/document.xml":b"\xfe\xff"+doc.encode("utf-16be")})),"DOCX 漢🍒\n\n")
        odt=('<office:document-content><office:automatic-styles>'
             '<style:style style:name="base"><style:text-properties fo:font-weight="bold" '
             'fo:color="#ed5577"/></style:style><style:style style:name="title" '
             'style:parent-style-name="base"><style:paragraph-properties '
             'fo:text-align="center"/></style:style></office:automatic-styles>'
             '<office:body><office:text><text:p text:style-name="title">Book</text:p>'
             '<text:list><text:list-item><text:p>Item<text:note>skip</text:note></text:p>'
             '</text:list-item></text:list></office:text></office:body></office:document-content>')
        path=self.archive("style.odt",{"META-INF/manifest.xml":"<manifest/>",
                                      "content.xml":odt.encode("utf-16")})
        self.assertEqual(self.convert(path),"Book\n\n• Item\n")
        s=Session(str(self.home),[path.name],rows=16,cols=81)
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("• Item",5),s.screen.text())
        self.assertEqual(s.screen.grid[1].index("B"),38)
        self.assertIn(b"38;2;237;85;119",s.received)
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(3))

    def test_zip_listing_and_inflate(self):
        paragraphs=[f"Line {i:04}: café &amp; tea" for i in range(2000)]
        doc="<w:document><w:body>"+"".join(f"<w:p><w:r><w:t>{p}</w:t></w:r></w:p>" for p in paragraphs)+"</w:body></w:document>"
        path=self.archive("test.docx",{"word/document.xml":doc})
        self.assertEqual(self.convert(path), "".join(f"Line {i:04}: café & tea\n\n" for i in range(2000)))
        listing=self.archive("a.jar",{"dir/你好.txt":"hello","file2":"abc"})
        tree=self.convert(listing)
        self.assertIn("2 files in 1 folder",tree)
        self.assertIn("├── dir/",tree)
        self.assertIn("│   └── 你好.txt",tree)
        self.assertIn("└── file2",tree)

    def test_archive_tree_is_read_only_searchable_and_exportable(self):
        path=self.archive("demo.zip",{
            "src/Main.hs":"not shown","src/util/helper.hs":"not shown",
            "README.md":"not shown","lib/界.txt":"not shown"})
        original=path.read_bytes()
        listing=self.convert(path)
        self.assertNotIn("not shown",listing)
        s=Session(str(self.home),[path.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("4 files in 3 folders",3),s.screen.text())
        self.assertIn("├── src/",s.screen.text())
        self.assertIn("└── helper.hs",s.screen.text())
        s.send(b"\x06helper.hs\r")
        self.assertTrue(s.wait_screen("Match 1 of 1",2),s.screen.text())
        s.send(b"no\x13")
        self.assertTrue(s.until(lambda:"read-only" in s.screen.text().lower(),2),s.screen.text())
        s.send(b"\x1b[115;6u")
        self.assertTrue(s.wait_screen("demo.txt",2))
        s.send(b"tree.txt\r")
        self.assertTrue(s.wait_screen("Exported",2),s.screen.text())
        self.assertEqual((self.home/"tree.txt").read_text(),listing)
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(2))
        self.assertEqual(path.read_bytes(),original)

    def test_odt_and_ods(self):
        doc=self.archive("note.odt",{"mimetype":"application/vnd.oasis.opendocument.text",
            "content.xml":"<body><text:p>First</text:p><text:p>Second &amp; final</text:p></body>"})
        self.assertEqual(self.convert(doc),"First\n\nSecond & final\n\n")
        sheet=self.archive("book.ods",{"mimetype":"application/vnd.oasis.opendocument.spreadsheet",
            "content.xml":"<table><table-row><table-cell><p>a,b</p></table-cell><table-cell value='42'/></table-row></table>"})
        self.assertEqual(self.convert(sheet),'"a,b",42')

    def test_xlsx_export_and_navigation(self):
        book=self.archive("book.xlsx",{
          "xl/workbook.xml":'<workbook><sheets><sheet name="One" r:id="r1"/><sheet name="Q1/Q2" r:id="r2"/></sheets></workbook>',
          "xl/_rels/workbook.xml.rels":'<Relationships><Relationship Id="r2" Target="worksheets/foo.xml"/></Relationships>',
          "xl/sharedStrings.xml":'<sst><si><t>One, two</t></si></sst>',
          "xl/worksheets/sheet1.xml":'<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>5</v></c></row>',
          "xl/worksheets/foo.xml":'<row><c r="A1" t="inlineStr"><is><t>Second</t></is></c></row>'})
        self.assertEqual(self.convert(book),'"One, two",5')
        self.assertEqual(self.convert(book,"--sheet","2"),"Second")
        self.assertEqual(self.convert(book,"--sheet","9"),"Second")
        old=book.read_bytes()
        s=Session(str(self.home),[book.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("Sheet 1/2",2),s.screen.text())
        s.send(b"]")
        self.assertTrue(s.wait_screen("Second",2),s.screen.text())
        s.send(b"oops\x13")
        self.assertTrue(s.until(lambda:"read-only" in s.screen.text().lower(),2),s.screen.text())
        s.send(b"\x1b[115;6u")
        self.assertTrue(s.wait_screen("Export As",2))
        self.assertTrue(s.wait_screen("book-Q1_Q2.csv",2),s.screen.text())
        s.send(b"copy.csv\r")
        self.assertTrue(s.wait_screen("Exported",2),s.screen.text())
        self.assertEqual((self.home/"copy.csv").read_text(),"Second\n")
        self.assertEqual(book.read_bytes(),old)
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(2))

    def test_calculated_workbook_view_export_and_find(self):
        book = self.archive("prices.xlsx", {
            "xl/workbook.xml": '<sheets><sheet name="Calc"/><sheet name="Data"/></sheets>',
            "xl/worksheets/sheet1.xml":
                '<row><c><f>CONCAT("total",SUM(Data!A:A))</f></c>'
                '<c><f>1+1</f><v>444</v></c><c><f>TODAY()</f></c>'
                '<c><f>IFERROR(1/0,"safe")</f></c></row>',
            "xl/worksheets/sheet2.xml":
                '<row><c><v>119</v></c></row><row><c><f>A1+11</f></c></row>'})
        before = book.read_bytes()
        self.assertEqual(self.convert(book), "total249,444,,safe")
        self.assertEqual(self.convert(book,"--sheet","2"), "119\n130")
        s=Session(str(self.home),[book.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("total249",3),s.screen.text())
        self.assertTrue(s.wait_screen("3 formulas computed, 1 not computed",2),s.screen.text())
        for keys,expected in [(b"\x1b[C","Cell B1"),(b"]\x1b[B","Cell A2"),
                              (b"\x1bt","ZIP"),(b"\x1bt","Cell A2"),(b"[","Cell B1")]:
            s.send(keys)
            self.assertTrue(s.wait_screen(expected,2),s.screen.text())
        s.send(b"\x1b[115;6u")
        self.assertTrue(s.wait_screen("Export As",2),s.screen.text())
        s.send(b"results.csv\r")
        self.assertTrue(s.wait_screen("Exported",2),s.screen.text())
        self.assertEqual((self.home/"results.csv").read_bytes(),b"total249,444,,safe\n")
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(2))
        (self.home/"results.csv").unlink()
        (self.home/"other.txt").write_text("outside\n")
        s=Session(str(self.home),["other.txt"])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("outside",2))
        s.send(b"\x1bOStotal249\x1bd\r")
        self.assertTrue(s.wait_screen("1 result in 1 file",4),s.screen.text())
        s.send(b"\x1b[B\x1b[B\r")
        self.assertTrue(s.wait_screen("Sheet 1 · A1",3),s.screen.text())
        self.assertIn("total249",s.screen.text())
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(2))
        self.assertEqual(book.read_bytes(),before)

    def test_ods_without_mime_uses_body_and_stored_display_text(self):
        book=self.archive("display.ods",{"content.xml":
            '<office:body><office:spreadsheet><table:table table:name="Tab">'
            '<table:table-row><table:table-cell office:value="4"/>'
            '<table:table-cell table:formula="of:=SUM([.A1:.A1];8)"/>'
            '<table:table-cell table:formula="of:=[.B1]+1" office:value="13">'
            '<text:p>$13.00</text:p></table:table-cell>'
            '<table:table-cell table:number-columns-repeated="16000"/></table:table-row>'
            '</table:table></office:spreadsheet></office:body>'})
        self.assertEqual(self.convert(book),"4,12,$13.00")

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
            spacing="\n" if name.endswith(".rtf") else "\n\n"
            self.assertEqual(self.convert(self.home/name),spacing.join(lines)+spacing)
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
        # One paragraph LF and one page separator. Both output paths
        # must preserve those bytes without adding a third terminator.
        expected = "A compressed text stream.\n\n"
        self.assertEqual(self.convert(path), expected)
        s = Session(str(self.home), [path.name], rows=20, cols=100)
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("PDF", 2), s.screen.text())
        s.send(b"\x1b[115;6u")
        self.assertTrue(s.wait_screen("Export As", 2), s.screen.text())
        s.send(b"pdf-text.txt\r")
        self.assertTrue(s.wait_screen("Exported", 2), s.screen.text())
        self.assertEqual((self.home/"pdf-text.txt").read_bytes(), expected.encode())
        self.assertEqual(path.read_bytes(), data)
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(2))
        path.write_bytes(data+b"\ntrailer <</Encrypt 8 0 R>>")
        result=subprocess.run([BINARY,str(path)],capture_output=True)
        self.assertNotEqual(result.returncode,0)
        self.assertIn("encrypted PDF — this view cannot decrypt it".encode(),result.stderr)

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
        # The image reader puts Edit first when a pixel protocol is active.
        # Hit the visible view switch just as the interactive footer does.
        footer = "".join(s.screen.grid[15])
        self.assertIn("a ASCII", footer)
        x = footer.index("a ASCII") + 1
        s.send(f"\x1b[<0;{x};16M\x1b[<0;{x};16m".encode())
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

    def test_rtf_centred_drag_reflow_and_copy(self):
        import base64, fcntl, struct, termios
        from pty_session import Screen
        for pixels in (False, True):
            with self.subTest(pixels=pixels):
                path=self.home/f"rich{int(pixels)}.rtf"
                long="A"*80+"end"
                original=("\ufeff  {\\rtf1{\\colortbl;\\red228\\green101\\blue123;}"
                          "\\qc\\fs32\\cf1 Book\\par\\pard\\plain "+long+
                          "\\page Last\\par}").encode()
                path.write_bytes(original)
                self.assertEqual(self.convert(path),"Book\n"+long+"\n\nLast\n")
                args=["--text-render","kitty"] if pixels else []
                s=Session(str(self.home),args+[path.name],rows=13,cols=81)
                self.addCleanup(s.close)
                self.assertTrue(s.wait_screen("Book",5),s.screen.text())
                self.assertEqual(s.screen.grid[1].index("B"),38)
                self.assertIn(b"38;2;228;101;123",s.received)
                if pixels:
                    s.send(b"\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t\x1b[?62;22c")
                    self.assertTrue(s.until(lambda:b"\x1b_Ga=p," in s.received,5))
                def copied(expected):
                    start=len(s.received)
                    s.send(b"\x03")
                    needle=b"\x1b]52;c;"+base64.b64encode(expected.encode())+b"\x07"
                    self.assertTrue(s.until(lambda:needle in s.received[start:],4),s.screen.text())
                s.send(b"\x1b[<0;39;2M\x1b[<32;43;2M\x1b[<0;43;2m")
                copied("Book")
                s.send(b"\x01")
                copied("Book\n"+"A"*80+"\nend\n\nLast")
                s.pump(.05)
                s.screen=Screen(13,61)
                fcntl.ioctl(s.fd,termios.TIOCSWINSZ,struct.pack("HHHH",13,61,61*8,13*16))
                s.pump(.35)
                start=len(s.received)
                s.send(b"\x03")
                s.pump(.2)
                self.assertNotIn(b"\x1b]52;c;",s.received[start:])
                s.send(b"\x01")
                copied("Book\n"+"A"*60+"\n"+"A"*20+"end\n\nLast")
                s.send(b"\x13\x11")
                self.assertTrue(s.wait_exit(5))
                self.assertEqual(path.read_bytes(),original)

    def test_rtf_dirty_preview_recovery_and_save_as_use_the_markup(self):
        path=self.home/"source.rtf"
        original=(b"{\\rtf1\\ansi\r\nHello\\par\r\n"
                  b"{\\pict\\pngblip 00ff1234}Hidden picture}")
        path.write_bytes(original)
        edited=original.replace(b"Hello", b"New Hello")
        s=Session(str(self.home),[path.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("Hidden picture",3),s.screen.text())
        s.send(b"\x1bt")
        self.assertTrue(s.wait_screen(r"{\rtf1",3))
        s.send(b"\x1b[B\x1b[HNew ")
        self.assertTrue(s.wait_screen(r"New Hello\par",3),s.screen.text())
        s.send(b"\x1bt")
        self.assertTrue(s.wait_screen("Formatted view",3),s.screen.text())
        self.assertFalse(s.screen.has(r"\pict"))
        s.send(b"\x1a")
        self.assertTrue(s.until(lambda: not s.screen.has("New Hello"),3))
        s.send(b"\x19")
        self.assertTrue(s.wait_screen("New Hello",3))
        s.kill(signal.SIGTERM)
        self.assertTrue(s.wait_exit(5))
        self.assertEqual(path.read_bytes(),original)
        journal=self.home/".cache/cmedit-rs/journal"
        records=list(journal.glob("*.cmj"))
        self.assertEqual(len(records),1)
        self.assertIn(b"\\pict\\pngblip 00ff1234",records[0].read_bytes())

        s=Session(str(self.home),[path.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("Unsaved Changes Recovered",4),s.screen.text())
        s.send(b"\r")
        self.assertTrue(s.wait_screen("New Hello",4),s.screen.text())
        self.assertFalse(s.screen.has(r"\pict"))
        s.send(b"\x1b[115;6u")
        self.assertTrue(s.wait_screen("Save As",3),s.screen.text())
        s.send(b"saved.rtf\r")
        copy=self.home/"saved.rtf"
        self.assertTrue(s.until(copy.exists,3),s.screen.text())
        self.assertEqual(copy.read_bytes(),edited)
        self.assertEqual(path.read_bytes(),original)
        s.send(b"\x1bt")
        self.assertTrue(s.wait_screen(r"\pict",3),s.screen.text())
        s.send(b"\x11")
        self.assertTrue(s.wait_exit(3))
        self.assertFalse(list(journal.glob("*.cmj")))

    def test_explicit_rtf_line_opens_the_source_and_reloads_in_preview(self):
        path=self.home/"source.rtf"
        original=b"{\\rtf1\\ansi\nHello\\par\nWorld}"
        path.write_bytes(original)
        s=Session(str(self.home),["+2",path.name])
        self.addCleanup(s.close)
        self.assertTrue(s.wait_screen("Ln 2,",3),s.screen.text())
        self.assertTrue(s.screen.has(r"{\rtf1"))
        s.send(b"New \x1bt\x13")
        edited=original.replace(b"Hello",b"New Hello")
        self.assertTrue(s.until(lambda:path.read_bytes()==edited,3),s.screen.text())
        self.assertFalse(s.screen.has(r"{\rtf1"))
        path.write_bytes(edited.replace(b"World",b"Elsewhere"))
        self.assertTrue(s.wait_screen("Elsewhere",5),s.screen.text())
        s.send(b"\x1a")
        self.assertTrue(s.wait_screen("World",3),s.screen.text())
        s.send(b"\x13\x11")
        self.assertTrue(s.wait_exit(4),s.screen.text())
        self.assertEqual(path.read_bytes(),edited)

if __name__=="__main__":
    unittest.main(verbosity=2)
