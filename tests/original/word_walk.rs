//! Walk a resolved document rather than its input XML. The toy package
//! identifies image payloads by their member name. Distinct font requests
//! are recorded before bundled fonts are shared.
use super::*;
use std::collections::HashSet;

fn sample() -> (Model, Vec<Request>) {
    let doc = document(
        r#"
<w:p>
 <w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>
 <w:r><w:rPr><w:rFonts w:ascii="Body"/></w:rPr><w:t>hello</w:t></w:r>
 <w:r><w:drawing><wp:anchor><wp:extent cx="1270000" cy="1270000"/><wp:wrapTopAndBottom/>
 <wpg:wgp>
 <wps:wsp><wps:spPr><a:prstGeom prst="rect"/><a:blipFill><a:blip r:embed="fill"/></a:blipFill></wps:spPr>
 <wps:txbx><w:txbxContent><w:p>
 <w:r><w:rPr><w:rFonts w:ascii="Inner"/></w:rPr><w:t>in a box</w:t></w:r>
 <w:r><w:drawing><wp:inline><pic:pic><a:blip r:embed="inner"/></pic:pic></wp:inline></w:drawing></w:r>
 </w:p></w:txbxContent></wps:txbx></wps:wsp>
 <wpg:grpSp><pic:pic><pic:blipFill><a:blip r:embed="pic"/></pic:blipFill></pic:pic></wpg:grpSp>
 </wpg:wgp></wp:anchor></w:drawing></w:r>
 <w:r><w:drawing><wp:inline><pic:pic><a:blip r:embed="inline"/></pic:pic></wp:inline></w:drawing></w:r>
 <w:r><w:footnoteReference w:id="2"/></w:r>
</w:p>
<w:tbl><w:tblGrid><w:gridCol w:w="100"/></w:tblGrid><w:tr><w:tc>
<w:p><w:r><w:rPr><w:rFonts w:ascii="Cell"/><w:b/></w:rPr><w:t>cell</w:t></w:r></w:p>
</w:tc></w:tr></w:tbl>
<w:sectPr><w:headerReference r:id="head"/></w:sectPr>"#,
    );
    let num = r#"<w:numbering><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0">
<w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:rPr><w:rFonts w:ascii="Label"/></w:rPr>
</w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#;
    let head = r#"<w:hdr><w:p><w:r><w:rPr><w:rFonts w:ascii="Header"/></w:rPr><w:t>head</w:t></w:r></w:p></w:hdr>"#;
    let note = r#"<w:footnotes><w:footnote w:id="2"><w:p><w:r><w:rPr><w:rFonts w:ascii="Note"/></w:rPr><w:footnoteRef/></w:r></w:p></w:footnote></w:footnotes>"#;
    let mut rels=r#"<Relationships><Relationship Id="head" Type="header" Target="header.xml"/><Relationship Id="notes" Type="footnotes" Target="footnotes.xml"/>"#.to_string();
    let names = ["inline", "fill", "pic", "inner"].map(|n| {
        rels += &format!("<Relationship Id='{n}' Type='image' Target='media/{n}.png'/>");
        format!("word/media/{n}.png")
    });
    rels += "</Relationships>";
    let mut files = vec![
        ("word/document.xml", doc.as_str()),
        ("word/numbering.xml", num),
        ("word/header.xml", head),
        ("word/footnotes.xml", note),
        ("word/_rels/document.xml.rels", &rels),
    ];
    files.extend(names.iter().map(|s| (s.as_str(), s.as_str())));
    resolve(&pkg(&files))
}

fn keys(src: &str, table: &str) -> Vec<Request> {
    let s = document(src);
    resolve(&pkg(&[
        ("word/document.xml", &s),
        ("word/fontTable.xml", table),
    ]))
    .1
}
fn western(text: &str) -> String {
    format!(
        "<w:p><w:r><w:rPr><w:rFonts w:ascii='Arial' w:hAnsi='Arial' w:eastAsia='SimSun' w:cs='Arial'/></w:rPr><w:t>{text}</w:t></w:r></w:p>"
    )
}
fn faces(t: &mut Checks, requests: &[Request]) {
    let fams: Vec<_> = requests.iter().map(|(n, _, _)| n.as_str()).collect();
    t.eq(
        8178,
        [
            "body",
            "label",
            "cell",
            "header",
            "note",
            "inner",
            "times new roman",
        ]
        .into_iter()
        .filter(|n| !fams.contains(n))
        .collect::<Vec<_>>(),
        Vec::<&str>::new(),
    );
    let key = |n: &str, b| (n.to_owned(), b, false);
    t.ok(
        8179,
        requests.starts_with(&[
            key("times new roman", false),
            key("label", false),
            key("body", false),
        ]) && requests.iter().collect::<HashSet<_>>().len() == requests.len()
            && requests.contains(&key("cell", true))
            && !requests.contains(&key("cell", false)),
    );
    let req = |s: &str| keys(&western(s), "");
    let latin = req("plain text");
    let mixed = req("ab中文");
    let asian = req("中文");
    let arial = key("arial", false);
    let song = key("simsun", false);
    t.eq(
        8180,
        [
            !req("plain text, café").contains(&song),
            latin.contains(&arial),
            mixed.contains(&song),
            !asian.contains(&arial),
            mixed.contains(&arial),
        ],
        [true; 5],
    );
    // There is no exposed character-needs mask. Observe whether the
    // resolver receives distinguishable requests for these classes, and
    // whether combining classes preserves both requests.
    let symbol = req("\u{f0b7}");
    let math = req("∑");
    let eq = keys(
        "<w:p><m:oMath><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath></w:p>",
        "",
    );
    t.eq(
        8181,
        [
            symbol.contains(&arial) && symbol != latin,
            math.contains(&arial) && math != latin,
            eq.iter().any(|k| k.0 == "cambria math"),
        ],
        [true; 3],
    );
    let distinct = ["a", "中", "\u{f0a7}", "∫", "א"]
        .map(req)
        .into_iter()
        .collect::<HashSet<_>>();
    t.eq(
        8182,
        (
            distinct.len(),
            mixed.contains(&song),
            mixed.contains(&arial),
            !latin.contains(&song),
        ),
        (5, true, true, true),
    );
    let table = "<w:fonts><w:font w:name='Foo Mono'><w:altName w:val='Bar Mono'/><w:altName w:val='Baz'/><w:family w:val='modern'/><w:pitch w:val='fixed'/></w:font></w:fonts>";
    let attempt = |family: &str, style: &str| {
        let xml = format!(
            "<w:p><w:r><w:rPr><w:rFonts w:ascii='{family}'/><w:{style}/></w:rPr><w:t>x</w:t></w:r></w:p>"
        );
        keys(&xml, table)
            .into_iter()
            .filter(|k| k.0 != "times new roman")
            .collect::<Vec<_>>()
    };
    t.eq(
        8183,
        (attempt("foo mono", "b"), attempt("Other", "i")),
        (
            vec![
                key("foo mono", true),
                key("bar mono", true),
                key("baz", true),
            ],
            vec![("other".into(), false, true)],
        ),
    );
    let many: String = (1..=400)
        .map(|n| {
            format!("<w:p><w:r><w:rPr><w:rFonts w:ascii='F{n}'/></w:rPr><w:t>x</w:t></w:r></w:p>")
        })
        .collect();
    t.eq(8184, keys(&many, "").len(), 256);
}

#[derive(Default)]
struct Seen {
    texts: Vec<(String, String)>,
    images: Vec<String>,
    objects: usize,
}
impl Seen {
    fn object(&mut self, o: &Object) {
        self.objects += 1;
        if let Graphic::Image { data, .. } = &o.graphic {
            self.images.push(String::from_utf8(data.to_vec()).unwrap());
        }
        if let Graphic::Composite(_, pictures) = &o.graphic {
            self.images.extend(
                pictures
                    .iter()
                    .map(|p| String::from_utf8(p.image.data.to_vec()).unwrap()),
            );
        }
        for it in &o.boxes {
            match &it.op {
                lines::Op::Object(o) => self.object(o),
                lines::Op::Text(f, g, _) => self
                    .texts
                    .push((g.iter().map(|c| c.ch).collect(), f.fmt.family.to_string())),
                _ => (),
            }
        }
    }
    fn story(&mut self, blocks: &[Block]) {
        for p in paragraphs(blocks) {
            for run in &p.runs {
                match &run.content {
                    Inline::Text(s) => self
                        .texts
                        .push((s.to_string(), run.font.fmt.family.to_string())),
                    Inline::Object(o) => self.object(o),
                    _ => (),
                }
            }
        }
    }
}
fn args(t: &mut Checks) {
    // Rust folds math rows directly into placed glyphs. Give each
    // argument a marker and count the markers in the resulting boxes.
    let source = [
        "<m:r><m:t>x</m:t></m:r>",
        "<m:aln/>",
        "<m:f><m:num>@</m:num><m:den>@</m:den></m:f>",
        "<m:sSubSup><m:e>@</m:e><m:sub>@</m:sub><m:sup>@</m:sup></m:sSubSup>",
        "<m:m><m:mr><m:e>@</m:e><m:e>@</m:e></m:mr><m:mr><m:e>@</m:e><m:e>@</m:e></m:mr></m:m>",
        "<m:d><m:e>@</m:e><m:e>@</m:e><m:e>@</m:e></m:d>",
        "<m:borderBox><m:e>@</m:e></m:borderBox>",
    ];
    t.eq(
        8192,
        source.map(|xml| {
            let xml = xml.replace('@', "<m:r><m:t>7</m:t></m:r>");
            let m = model(&format!("<w:p><m:oMath>{xml}</m:oMath></w:p>"));
            objects(&m)
                .iter()
                .map(|o| text_ops(&o.boxes).matches('7').count())
                .sum::<usize>()
        }),
        [0, 0, 2, 3, 4, 3, 1],
    );
}
fn ords(m: &Model) -> Vec<usize> {
    paragraphs(&m.blocks).iter().map(|p| p.line).collect()
}
fn force(m: &Model) -> bool {
    let mut seen = Seen::default();
    seen.story(&m.blocks);
    for story in m.stories.values().chain(m.notes.values()) {
        seen.story(story);
    }
    std::hint::black_box(seen);
    if m.blocks.is_empty() {
        return true;
    }
    let mut flow = layout::Flow::new(m, Default::default(), 48 << 20, &|| false);
    for i in 0..PAGES {
        let Ok((mut page, last)) = flow.page(i) else {
            return false;
        };
        page.finish();
        if page.cost() == 0 {
            return false;
        }
        if last {
            return true;
        }
    }
    false
}
pub(super) fn run(t: &mut Checks) {
    let (m, requests) = sample();
    faces(t, &requests);
    let mut seen = Seen::default();
    seen.story(&m.blocks);
    seen.images.sort();
    t.eq(
        8185,
        seen.images.as_slice(),
        [
            "word/media/fill.png",
            "word/media/inline.png",
            "word/media/inner.png",
            "word/media/pic.png",
        ],
    );
    let r = pkg(&[
        (
            "word/document.xml",
            &document(
                "<w:p><w:r><w:drawing><a:blip r:embed='a'/></w:drawing><w:drawing><emf/></w:drawing></w:r></w:p>",
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            "<Relationships><Relationship Id='a' Type='image' Target='a.png'/></Relationships>",
        ),
        ("word/a.png", "a.png"),
    ]);
    let (images, _) = resolve(&r);
    let names = objects(&images)
        .iter()
        .map(|o| {
            let mut tmp = Seen::default();
            tmp.object(o);
            tmp.images
        })
        .collect::<Vec<_>>();
    t.eq(8186, names, [vec!["a.png".to_owned()], vec![]]);
    for story in m.stories.values().chain(m.notes.values()) {
        seen.story(story)
    }
    t.eq(8187, seen.objects, 3);
    let expected = [
        ("1.", "Label"),
        ("hello", "Body"),
        ("in a box", "Inner"),
        ("cell", "Cell"),
        ("head", "Header"),
    ];
    t.eq(
        8188,
        expected.map(|(text, family)| seen.texts.iter().any(|(s, f)| s == text && f == family)),
        [true; 5],
    );
    let empty = Model::default();
    t.ok(8189, ords(&m) == [0, 1] && ords(&empty).is_empty());
    let mut repeated = model(&"<w:p><w:r><w:t>x</w:t></w:r></w:p>".repeat(5));
    let wanted = [0, 1, 1, 2, 2];
    for (b, n) in repeated.blocks.iter_mut().zip(wanted) {
        let Block::Para(p) = b else { unreachable!() };
        p.line = n;
    }
    let actual = ords(&repeated);
    t.ok(8190, actual == wanted && actual.is_sorted());
    let complex = document(
        "<w:p><m:oMathPara><m:oMath><m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d><m:borderBox><m:e/></m:borderBox></m:oMath></m:oMathPara><w:r><w:endnoteReference w:id='3'/></w:r></w:p>",
    );
    let (mut rich, _) = resolve(&pkg(&[
        ("word/document.xml", &complex),
        (
            "word/fontTable.xml",
            "<w:fonts><w:font w:name='A'><w:altName w:val='B'/></w:font></w:fonts>",
        ),
    ]));
    rich.warn("note");
    t.eq(8191, [&m, &empty, &rich].map(force), [true; 3]);
    args(t);
}
