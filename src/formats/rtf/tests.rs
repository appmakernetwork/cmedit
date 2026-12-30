use super::*;
#[test]
fn destinations_styles_and_unicode() {
    let d=read(r"{\rtf1\ansi{\fonttbl secret;}{\*\generator hidden;}\b Heading\b0\par\v hide\v0 shown\par Caf\'e9 \u233?X \ldblquote q\rdblquote \emdash end\par}").unwrap();
    assert_eq!(d.body.text(), "Heading\nshown\nCafé éX “q”—end");
    assert!(d.spans[0].style.bold);
    assert_eq!(
        read(r"{\rtf1\uc2 [\u233??]\uc1\u-10179?\u-8704?}")
            .unwrap()
            .body
            .text(),
        "[é]😀"
    )
}

#[test]
fn bounds_and_skipped_contents() {
    let source = "\u{feff} \n {\\rtf1 \\uc1 \\u945\\'3f\\bin5 {a{}bX{\\*\\unknown\\bin3 }}}}Y}";
    assert!(looks_like(source.as_bytes()));
    assert_eq!(read(source).unwrap().body.text(), "αXY");
    assert_eq!(
        read(r"{\rtf1\uc0 \u55357 [\u1114112000000000000000000]}")
            .unwrap()
            .body
            .text(),
        "�[\u{f4240}]"
    );
    assert!(read(r"{\rtf1}}").is_err());
    assert!(read(&format!(r"{{\rtf1{}", "{".repeat(256))).is_err());
    assert!(read(&format!(r"{{\rtf1{}", "x".repeat(LIMIT))).is_err());
    for s in [
        r"{\rtf1",
        r"{\rtf1\b",
        r"}}}}",
        r"{\rtf1 \u",
        r"{\rtf1 \'z",
        r"{\rtf1 \'",
        r"{\rtf1 {\*\unknown",
        r"{\rtf1 \uc99 \u65?x",
        r"{\rtf1 \bin1 🍒é}",
    ] {
        let _ = read(s);
    }
}

#[test]
fn soft_break_bias_does_not_extend_matches_to_the_next_line() {
    let mut d = read(r"{\rtf1 abcdefghi\par zzz}").unwrap();
    let layout = d.formatted.as_mut().unwrap();
    let shown = layout.fit(&d.body, 3, 4);
    assert_eq!(shown.text(), "abc\ndef\nghi\nzzz");
    use crate::buffer::Pos;
    assert_eq!(layout.position(&shown, 3), Pos::start(1));
    assert_eq!(layout.range_end(&shown, 3), shown.eol(0));
    assert_eq!(layout.range_end(&shown, 10), Pos::start(3));
    for i in 0..=d.body.stream_len() {
        assert_eq!(layout.offset(&shown, layout.position(&shown, i)), i);
        assert_eq!(layout.offset(&shown, layout.range_end(&shown, i)), i);
    }
}

fn render_sample(mut d: Section, width: usize, tab: usize) -> String {
    use std::fmt::Write;
    if width == 0 {
        use crate::formats::{Kind, Reader};
        let published = d.formatted.as_ref().unwrap().count > 0;
        let r = Reader::new(Kind::Rtf, vec![d]);
        let out = r.export();
        return out
            .stream()
            .chain(published.then_some('\n'))
            .map(|c| (c as u32).to_string())
            .collect::<Vec<_>>()
            .join(" ");
    }
    let layout = d.formatted.as_mut().unwrap();
    let shown = layout.fit(&d.body, width, tab);
    let mut rows = Vec::new();
    for i in 0..shown.lines() {
        let line = layout.line(i).unwrap();
        let mut out = format!("{} {}", line.pad, u8::from(line.rule));
        for (j, c) in shown.line(i).chars().enumerate() {
            let offset = line.start as usize + j;
            let span = d.spans.iter().find(|s| (s.start..s.end).contains(&offset));
            let style = span.map(|s| s.style).unwrap_or_default();
            write!(
                out,
                " {}/{}{}{}{}",
                c as u32,
                u8::from(style.bold),
                u8::from(style.italic),
                u8::from(style.underline),
                u8::from(style.strike)
            )
            .unwrap();
            if let Some([r, g, b]) = span.and_then(|s| s.color) {
                write!(out, "/{r},{g},{b}").unwrap();
            }
        }
        rows.push(out);
    }
    rows.join("|")
}

#[test]
#[ignore = "make parity-rtf builds the Haskell reference"]
fn reference_layout() {
    use std::fmt::Write;
    let mut samples=vec![
        r"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\froman Times;}}{\colortbl;\red0\green0\blue0;\red200\green0\blue0;}{\*\generator Riched20;}{\info{\title Secret}}\pard\qc\b Heading\b0\par\pard\ql Plain \i slanted\i0  and \cf2 red\cf0  and \ul under\ulnone .\par\pard\v hidden\v0 shown\par\pard Caf\'e9 \u233?X \ldblquote q\rdblquote \emdash end\par}",
        r"{\rtf1\li600\fi-241{\*\pntext \bullet\tab}Bullet text\line new line\par\pard\qr 43.25\page A\sect B\par}",
        r"{\rtf1\qc\fs32 Enormous\fs20  letter {\b A{\i B}C}\strike D\strike0 \ulth E\ulnone F\par}",
        r"{\rtf1\uc2 [\u233??]\uc1 [\u945\'3f]\u960\tab X\uc0 \u55357 \u111411200000000\par}",
        r"{\rtf1 {\header off}{\footnote skip}{\field{\*\fldinst HYPERLINK}{\fldrslt Link}}{\pict\pngblip 0fff} A\cell B\cell\row\par}",
        r"{\rtf1\li240\fi-120 X\tab wide 界\line áa\tab Z\line\line fin\par\pard {\listtext 1.\tab}Numbered words\par}",
        r"{\rtf1 A\par\par B\line\par\page\sect\par\par}",
    ].into_iter().map(String::from).collect::<Vec<_>>();
    let mut seed = 0x776652u64;
    let mut choose = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 32) as usize) % n
    };
    let words = [
        r"{\b abc}",
        r"\v gone\v0 ",
        r"{\i italic}",
        r"\tab ",
        r"\line ",
        r"{\ul under}",
        r"\u233?",
        r"\~",
        "a\u{301}",
        "🍒",
        "界",
        " ",
        "longunbrokenword",
        r"\emdash ",
        r"\bullet ",
        r"{\fs34\cf1 head}",
        r"{\strike\cf2 cross}",
        r"{\*\ignore hidden}",
        r"\{",
        "text ",
    ];
    for _ in 0..60 {
        let mut input =
            String::from(r"{\rtf1{\colortbl;\red8\green116\blue55;\red146\green20\blue255;}");
        for _ in 0..3 {
            let align = ["ql", "qc", "qr", "qj"][choose(4)];
            write!(
                input,
                r"\pard\{align}\li{}\fi{} ",
                choose(1300),
                choose(960) as isize - 650
            )
            .unwrap();
            for _ in 0..16 {
                input.push_str(words[choose(words.len())]);
            }
            input.push_str([r"\par", r"\page", r"\sect"][choose(3)]);
        }
        input.push('}');
        samples.push(input);
    }
    compare("rtf", &samples, |s| read(s).unwrap());
}
fn compare(kind: &str, samples: &[String], parse: impl Fn(&str) -> Section) {
    use std::{
        fmt::Write,
        process::{Command, Stdio},
    };
    let mut input = String::new();
    let mut cases = Vec::new();
    for source in samples {
        for (width, tab) in [
            (0, 0),
            (1, 8),
            (7, 4),
            (13, 3),
            (20, 8),
            (29, 4),
            (40, 8),
            (80, 8),
            (100, 2),
        ] {
            write!(input, "{width} {tab}").unwrap();
            for c in source.chars() {
                write!(input, " {}", c as u32).unwrap();
            }
            input.push('\n');
            cases.push((source, width, tab));
        }
    }
    let mut child = Command::new("target/hs-oracle")
        .args(["rich", kind])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        std::io::Write::write_all(&mut stdin, input.as_bytes()).unwrap()
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success());
    let reference = String::from_utf8(output.stdout).unwrap();
    assert_eq!(reference.lines().count(), cases.len());
    let mut rows = 0;
    let mut glyphs = 0;
    for ((source, width, tab), expected) in cases.iter().zip(reference.lines()) {
        let actual = render_sample(parse(source), *width, *tab);
        assert_eq!(actual, expected, "{source} at {width} cells tab {tab}");
        if *width == 0 {
            continue;
        }
        rows += actual.split('|').count();
        glyphs += actual.matches(' ').count() - actual.split('|').count();
    }
    println!(
        "{} {kind} exports and {} layouts matched across {rows} rows and {glyphs} characters",
        samples.len(),
        cases.len() - samples.len()
    );
}

#[test]
#[ignore = "make parity-rtf builds the Haskell reference"]
fn reference_layout_docx() {
    let mut samples = Vec::new();
    let mut add = |body: &str| {
        samples.push(format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#))
    };
    add(
        r#"<w:p><w:r><w:t>first</w:t></w:r></w:p><w:p/><w:p><w:r><w:br w:type="page"/></w:r><w:r><w:t>second</w:t></w:r></w:p>"#,
    );
    add(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading 1"/></w:pPr><w:r><w:t>Title</w:t></w:r><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t> after</w:t></w:r></w:p><w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>p2</w:t></w:r></w:p>"#,
    );
    add(
        r#"<w:tbl><w:tblPr><w:jc w:val="center"/></w:tblPr><w:tr><w:tc><w:p><w:r><w:t>coffee</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>tea</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>water</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    add(
        r#"<w:p><w:r><w:t>Hello </w:t><w:sym w:char="F0B7"/><w:t>World</w:t><w:br/><w:tab/><w:noBreakHyphen/></w:r><w:del><w:r><w:t>deleted</w:t></w:r></w:del><w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r><w:r><w:t>visible</w:t></w:r></w:p>"#,
    );
    add(
        r#"<w:p><w:r><w:rPr><w:i/><w:b w:val="off"/><w:u w:val="single"/><w:strike/></w:rPr><w:t>Styled</w:t></w:r><w:r><w:rPr><w:u w:val="none"/><w:color w:val="auto"/></w:rPr><w:t>Plain</w:t></w:r></w:p>"#,
    );
    for align in ["left", "center", "both", "end"] {
        for indent in [
            r#"w:left="720" w:hanging="360""#,
            r#"w:start="130" w:firstLine="480""#,
            "",
        ] {
            for list in ["", r#"<w:numPr><w:ilvl w:val="2"/></w:numPr>"#] {
                add(&format!(
                    r#"<w:p><w:pPr><w:jc w:val="{align}"/><w:ind {indent}/>{list}</w:pPr><w:r><w:rPr><w:color w:val="C48012"/><w:b/><w:i/></w:rPr><w:t>Café &amp; tea, 日本語 and water</w:t></w:r><w:r><w:t> with milk.</w:t><w:br/><w:t>one</w:t><w:tab/><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>Last</w:t></w:r></w:p>"#
                ));
            }
        }
    }
    compare("docx", &samples, |s| {
        crate::formats::docx::reflow(s, &|| false).unwrap()
    });
}

#[test]
#[ignore = "make parity-rtf builds the Haskell reference"]
fn reference_layout_odt() {
    let mut samples = Vec::new();
    let mut add = |styles: &str, body: &str| {
        samples.push(format!("<office:document-content><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"))
    };
    let base = r##"<style:style style:name="T1"><style:text-properties fo:font-weight="bold"/></style:style><style:style style:name="T2" style:parent-style-name="T1"><style:text-properties fo:font-style="italic" fo:color="#cc0066"/></style:style><style:style style:name="T3"><style:text-properties style:text-underline-style="solid" style:text-line-through-style="solid" fo:font-size="14pt"/></style:style><style:style style:name="plain" style:parent-style-name="T2"><style:text-properties fo:font-weight="normal" fo:font-style="normal" fo:color="automatic"/></style:style>"##;
    add(
        base,
        r#"<text:p>a<text:span text:style-name="T2">b<text:span text:style-name="plain">c</text:span>e</text:span>f</text:p><text:p text:style-name="T1">The <text:a>inner</text:a> <text:span text:style-name="T3">style</text:span>.</text:p>"#,
    );
    add(
        "",
        r#"<text:p>one</text:p><text:p/><text:p>two<text:s text:c="4"/>spaces<text:tab/>tab<text:line-break/>line</text:p><text:h text:outline-level="3">Heading</text:h>"#,
    );
    add(
        "",
        "<text:p>a\n   b &amp; c<office:annotation><text:p>unwanted</text:p></office:annotation><text:note>noise</text:note></text:p>",
    );
    add(
        "",
        r#"<text:list><text:list-item><text:p>First</text:p></text:list-item><text:list-item><text:p>Another item in the last paragraph</text:p></text:list-item></text:list>"#,
    );
    add(
        "",
        r#"<table:table><table:table-row><table:table-cell><text:p>abc</text:p></table:table-cell><table:table-cell><text:p>xyz</text:p></table:table-cell></table:table-row></table:table>"#,
    );
    for align in ["center", "left", "end", "justify"] {
        for len in ["0.5in", "1cm", "15mm", "36pt", "3pc", "48px", "0"] {
            add(
                &format!(
                    r#"{base}<style:style style:name="P" style:parent-style-name="T2"><style:paragraph-properties fo:text-align="{align}" fo:margin-left="{len}" fo:text-indent="-0.25in"/></style:style>"#
                ),
                r#"<text:p text:style-name="P">Some <text:span text:style-name="T3">accented</text:span> words, café or tea。<text:line-break/>One more line.</text:p><text:p>normal</text:p>"#,
            );
        }
    }
    compare("odt", &samples, |s| {
        crate::formats::office::odt::read(s, &|| false).unwrap()
    });
}

#[test]
#[ignore = "make parity-rtf builds the Haskell reference"]
fn reference_layout_epub() {
    let mut samples = Vec::new();
    let mut add = |body: &str| {
        samples.push(format!(
            "<html><head><title>T</title><style>hidden</style></head><body>{body}</body></html>"
        ))
    };
    for body in [
        "<p>one</p><p>two</p>",
        "<p>\n   one    two\n</p><p><em>a</em> <em>b</em></p>",
        "<pre>  a   b\n    one\ttwo\n</pre>",
        "<p><b>a<i>b</i>c</b> <u>under</u> <del>was</del> <ins>now</ins></p>",
        "<ul><li>a</li></ul><ol><li>x</li><li>y</li></ol>",
        "<p>keep</p><script>hidden</script><style>p{}</style><p><img src='abc' alt='a cat'/></p>",
        "<p>a<br/>b</p><hr/><p>after</p>",
        "<div><div></div><p>only</p><div/></div>",
        "<table><tr><th>name</th><th>price</th></tr><tr><td>test</td><td>5.40</td></tr></table>",
        "<blockquote><p>outer</p><blockquote><p>inner</p></blockquote></blockquote>",
        "<p>漢<rt>omit</rt>字<rp>noise</rp> still visible.</p>",
        "<p>Start &amp; the <var>variable</var>, <dfn>definition</dfn> and a <cite>reference</cite>.</p>",
    ] {
        add(body);
    }
    for level in 1..=6 {
        for align in ["left", "center", "right", "justify"] {
            add(&format!(
                r#"<h{level} align="{align}">Heading {level}</h{level}><blockquote><p align="{align}">A <strong>second</strong> paragraph with <em>mixed</em> text.</p></blockquote><aside>Foot.</aside>"#
            ));
        }
    }
    compare("epub", &samples, |s| {
        crate::formats::office::html::read(s, &|| false)
            .unwrap()
            .unwrap()
    });
}

#[test]
fn literal_runs_stop_for_groups_hidden_text_fallbacks_and_controls() {
    let d = read("{\\rtf1\\uc2 {\\b A雪\\u233??x\r\n☀}{\\v hidden}{\\*\\private nope}\\uc0\\u55357 Z\\{end\\}}").unwrap();
    assert_eq!(d.body.text(), "A雪éx☀�Z{end}");
    assert_eq!(d.spans.len(), 1);
    assert!(d.spans[0].style.bold);
    assert_eq!((d.spans[0].start, d.spans[0].end), (0, 5));
}
