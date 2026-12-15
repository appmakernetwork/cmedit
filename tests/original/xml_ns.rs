//! XmlNsSpec. Work at the OOXML parser's own boundaries: URI resolution,
//! start/end events, bounded element trees and the streaming body callback.
use super::{
    Element as E,
    Ns::{self, *},
    body, namespace, parse_with, resolve, supports, tree,
};
use crate::{
    formats::xml::{self, Event},
    original::Checks,
};
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const WS: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const DOC: &str = r#"<w:p><w:r><w:t>x</w:t></w:r></w:p>"#;

pub(crate) fn run(t: &mut Checks) {
    names(t);
    helpers(t);
    branches(t);
    bounds(t);
    values(t);
    handoff(t);
}

fn qualified<'a>(e: &E<'a>) -> Vec<(Ns, &'a str)> {
    let mut out = vec![];
    e.visit(&mut |c| {
        out.push((c.ns, c.name));
        true
    });
    out
}
fn names(t: &mut Checks) {
    let pairs = [
        ("wordprocessingml/2006/main", "wordprocessingml/main", Word),
        ("drawingml/2006/main", "drawingml/main", Drawing),
        (
            "drawingml/2006/wordprocessingDrawing",
            "drawingml/wordprocessingDrawing",
            WordDrawing,
        ),
        ("drawingml/2006/picture", "drawingml/picture", Picture),
        ("drawingml/2006/chart", "drawingml/chart", Chart),
        ("drawingml/2006/diagram", "drawingml/diagram", Diagram),
        ("officeDocument/2006/math", "officeDocument/math", Math),
        (
            "officeDocument/2006/relationships",
            "officeDocument/relationships",
            Relationship,
        ),
        (
            "officeDocument/2006/extended-properties",
            "officeDocument/extendedProperties",
            Extended,
        ),
    ];
    t.ok(
        8328,
        pairs.iter().all(|(trans, strict, ns)| {
            namespace(&format!("http://schemas.openxmlformats.org/{trans}")) == *ns
                && namespace(&format!("http://purl.oclc.org/ooxml/{strict}")) == *ns
        }),
    );
    let singles = [
        (MC, Markup),
        (WPS, Shape),
        (
            "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup",
            Group,
        ),
        (
            "http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas",
            Canvas,
        ),
        (
            "http://schemas.microsoft.com/office/drawing/2008/diagram",
            DiagramDrawing,
        ),
        (
            "http://schemas.microsoft.com/office/drawing/2016/SVG/main",
            Svg,
        ),
        ("urn:schemas-microsoft-com:vml", Vml),
        ("urn:schemas-microsoft-com:office:office", Office),
        ("urn:schemas-microsoft-com:office:word", Word10),
        (
            "http://schemas.openxmlformats.org/package/2006/relationships",
            PackageRel,
        ),
        (
            "http://schemas.openxmlformats.org/package/2006/content-types",
            ContentTypes,
        ),
        (
            "http://schemas.openxmlformats.org/package/2006/metadata/core-properties",
            Core,
        ),
        ("http://purl.org/dc/elements/1.1/", DublinCore),
        (
            "http://schemas.openxmlformats.org/drawingml/2006/lockedCanvas",
            LockedCanvas,
        ),
        (
            "http://purl.oclc.org/ooxml/drawingml/lockedCanvas",
            LockedCanvas,
        ),
    ];
    t.ok(8329, singles.iter().all(|(s, ns)| namespace(s) == *ns));
    t.eq(
        8330,
        [
            "http://example.com/x",
            "",
            "  ",
            &format!(" {W}\n"),
            &W.to_uppercase(),
        ]
        .map(namespace),
        [Other, Unqualified, Unqualified, Word, Other],
    );
    t.ok(
        8331,
        namespace(W) != namespace(A)
            && namespace("urn:schemas-microsoft-com:vml")
                != namespace("urn:schemas-microsoft-com:office:office"),
    );
    let odd = format!(
        "<ns0:document xmlns:ns0='{WS}' xmlns:d='{A}'><ns0:body><d:p/></ns0:body></ns0:document>"
    );
    t.eq(
        8332,
        qualified(&tree(&odd).unwrap()),
        [(Word, "document"), (Word, "body"), (Drawing, "p")],
    );
    let s = format!("<x:a xmlns:x='{W}'><x:b xmlns:x='{A}'><x:c/></x:b><x:d/></x:a>");
    let reb = tree(&s).unwrap();
    t.eq(
        8333,
        qualified(&reb),
        [(Word, "a"), (Drawing, "b"), (Drawing, "c"), (Word, "d")],
    );
    let default = format!(
        "<document xmlns='{W}'><body><p xmlns='{A}'><r/></p><q xmlns=''><s/></q><t/></body></document>"
    );
    let d = tree(&default).unwrap();
    t.eq(
        8334,
        qualified(&d),
        [
            (Word, "document"),
            (Word, "body"),
            (Drawing, "p"),
            (Drawing, "r"),
            (Unqualified, "q"),
            (Unqualified, "s"),
            (Word, "t"),
        ],
    );
    let attrs =
        format!("<w:p xmlns:w='{W}' xmlns='{W}' w:val='1' val='2' xml:space='preserve' zz:q='3'/>");
    let p = tree(&attrs).unwrap();
    t.eq(
        8335,
        (p.attr("val").into_owned(), p.attr("w:val").into_owned()),
        ("2".to_owned(), "1".to_owned()),
    );
    t.ok(
        8336,
        p.attr("xml:space") == "preserve"
            && p.attr("zz:q") == "3"
            && resolve(&[], "xml") == Xml
            && resolve(&[], "zz") == Other,
    );
    t.eq(8337, p.tag.attributes().count(), 4);
    t.eq(
        8338,
        qualified(&tree("<zz:a><b/></zz:a>").unwrap()),
        [(Other, "a"), (Unqualified, "b")],
    );
    let scope = [("x", reb.ns), ("x", reb.children[0].ns)];
    t.eq(
        8339,
        [
            resolve(&scope[..1], "x"),
            resolve(&scope, "x"),
            resolve(&scope, "nope"),
            resolve(&[], ""),
            resolve(&[], "xml"),
            resolve(&[("", d.ns)], ""),
        ],
        [Word, Drawing, Other, Unqualified, Xml, Word],
    );
}

fn helpers(t: &mut Checks) {
    let xml = format!(
        r#"<?xml version='1.0'?>
<w:document xmlns:w='{W}' xmlns:r='{R}'>
  <w:body>
    <w:p>
      <w:pPr><w:jc w:val='center'/><w:keepNext/><w:b w:val='0'/></w:pPr>
      <w:r><w:t xml:space='preserve'> </w:t></w:r>
      <w:r><w:t>a &amp; b</w:t><w:drawing r:id='rId7'/></w:r>
    </w:p>
  </w:body>
</w:document>"#
    );
    let doc = tree(&xml).unwrap();
    let b = doc.child("body").unwrap();
    let p = b.child("p").unwrap();
    let pr = p.child("pPr").unwrap();
    t.ok(
        8340,
        b.children.len() == 1 && b.text.is_empty() && p.all("r").map(E::words).eq([" ", "a & b"]),
    );
    t.ok(
        8341,
        p.ns == Word
            && p.all("r").count() == 2
            && pr.get("jc") == "center"
            && !b.all("p").any(|e| e.ns == Drawing)
            && pr.child("ind").is_none(),
    );
    t.eq(
        8342,
        ["keepNext", "b", "i"].map(|s| pr.flag(s)),
        [Some(true), Some(false), None],
    );
    let dr = p.find("drawing").unwrap();
    t.eq(
        8343,
        (dr.attr("r:id") == "rId7", dr.attr("id").is_empty()),
        (true, true),
    );
    let c = tree(
        "<c:gapWidth xmlns:c='http://schemas.openxmlformats.org/drawingml/2006/chart' val='150'/>",
    )
    .unwrap();
    let jc = pr.child("jc").unwrap();
    t.ok(
        8344,
        c.val() == "150"
            && jc.val() == "center"
            && (c.ns, c.name) == (Chart, "gapWidth")
            && (jc.ns, jc.name) == (Word, "jc"),
    );
    t.eq(8345, p.words(), " a & b");
    let inner = format!("<w:body xmlns:w='{W}'><w:p><w:r/></w:p><w:tbl/><w:p>x</w:p></w:body>");
    let mut list = vec![];
    let read = body(&inner, &|| false, |e| {
        list.push(e);
        Ok(())
    });
    t.ok(8346,read.is_ok() && matches!(&list[..],[a,b,c] if (a.ns,a.name,b.ns,b.name)==(Word,"p",Word,"tbl")&&c.text=="x"));
    t.ok(8347, ["", "</r>", "x"].iter().all(|s| tree(s).is_none()));
    let mut after_first = None;
    let mut skip = true;
    let skipped = body(&inner, &|| false, |e| {
        if skip {
            skip = false
        } else {
            after_first.get_or_insert(e.name);
        }
        Ok(())
    });
    t.ok(
        8348,
        skipped.is_ok()
            && after_first == Some("tbl")
            && matches!(xml::parse("</r>").next(), Some(Event::End(_)))
            && xml::parse("").next().is_none(),
    );
    let s = format!("<w:a xmlns:w='{W}'/>");
    t.ok(
        8349,
        [s.as_str(), &format!("\u{feff}{s}")]
            .iter()
            .all(|s| tree(s).is_some_and(|e| (e.ns, e.name) == (Word, "a")))
            && ["", "just text", "<!-- c -->"]
                .iter()
                .all(|s| tree(s).is_none()),
    );
    let e = tree("<a><b/><b/></a>").unwrap();
    t.ok(
        8350,
        matches!(&e.children[..],[x,y] if (x.ns,x.name)==(y.ns,y.name)),
    );
}

fn branches(t: &mut Checks) {
    let hdr = format!("xmlns:mc='{MC}' xmlns:wps='{WPS}' xmlns:unk='http://example.com/new'");
    let choice =
        |req: &str, inner: &str| format!("<mc:Choice Requires='{req}'>{inner}</mc:Choice>");
    let fb = "<mc:Fallback><old/></mc:Fallback>";
    let alt = |body: &str| format!("<mc:AlternateContent {hdr}>{body}</mc:AlternateContent>");
    let kids = |s: &str, accept: fn(Ns) -> bool| {
        parse_with(s, &|| false, None, 100, accept)
            .unwrap()
            .children
            .iter()
            .map(|e| e.name.to_string())
            .collect::<Vec<_>>()
    };
    let pick = |c: &str| kids(&alt(c), supports);
    let with = |req| pick(&(choice(req, "<new/>") + fb));
    t.eq(8351, with("wps"), ["new"]);
    t.ok(8352, with("unk") == ["old"] && with("wps unk") == ["old"]);
    t.eq(8353, with("wps nowhere"), ["old"]);
    t.eq(
        8354,
        pick(&(choice("unk", "<a/>") + &choice("wps", "<b/>") + &choice("wps", "<c/>") + fb)),
        ["b"],
    );
    t.ok(
        8355,
        pick(&format!("<mc:Choice><new/></mc:Choice>{fb}")) == ["old"] && with("  ") == ["old"],
    );
    t.ok(
        8356,
        pick(&choice("unk", "<new/>")).is_empty() && pick("").is_empty(),
    );
    let yes = format!("<mc:Choice Requires='p' xmlns:p='{WPS}'><new/></mc:Choice>{fb}");
    let no = format!(
        "<mc:Choice Requires='wps' xmlns:wps='http://example.com/other'><new/></mc:Choice>{fb}"
    );
    t.ok(8357, pick(&yes) == ["new"] && pick(&no) == ["old"]);
    let supported = alt(&(choice("wps", "<new/>") + fb));
    let any = alt(&(choice("unk", "<a/>") + &choice("wps", "<b/>") + fb));
    t.ok(
        8358,
        kids(&supported, supports) == ["new"]
            && with("unk") == ["old"]
            && kids(&supported, |_| false) == ["old"]
            && kids(&any, |_| true) == ["a"]
            && pick(&choice("unk", "<new/>")).is_empty(),
    );
    t.eq(
        8359,
        [Canvas, Shape, Group, Other, Unqualified].map(supports),
        [false, true, true, false, false],
    );
    let nested = format!(
        "<mc:AlternateContent>{}<mc:Fallback><b/><c/></mc:Fallback></mc:AlternateContent>",
        choice("zz", "<deep/>")
    );
    let run = format!(
        "<r {hdr}><a/><mc:AlternateContent>{}{fb}</mc:AlternateContent><d/></r>",
        choice("wps", &nested)
    );
    let r = tree(&run).unwrap();
    t.ok(
        8360,
        r.children.iter().map(|e| e.name).eq(["a", "b", "c", "d"])
            && r.find("AlternateContent").is_none(),
    );
    let s = format!(
        "<p {hdr}><mc:AlternateContent>{}<mc:Fallback><t>box</t></mc:Fallback></mc:AlternateContent></p>",
        choice("wps", "<t>box</t>")
    );
    let boxed = tree(&s).unwrap();
    t.ok(
        8361,
        boxed.words() == "box"
            && boxed.all("t").count() == 1
            && boxed.child("t").is_some_and(|e| e.ns == Unqualified),
    );
    let root = tree(&supported).unwrap();
    t.ok(
        8362,
        (root.ns, root.name) == (Markup, "AlternateContent")
            && root.children.iter().map(|e| e.name).eq(["new"]),
    );
    let source = format!(
        "<p {hdr}><mc:AlternateContent>{}{fb}</mc:AlternateContent></p>",
        choice("wps", "<new/>")
    );
    t.ok(
        8363,
        kids(&source, |_| true) == ["new"] && kids(&source, |_| false) == ["old"],
    );
    let s = format!(
        "<p xmlns:mc='{MC}' xmlns:wp14='http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing'><mc:AlternateContent>{}<mc:Fallback><off/></mc:Fallback></mc:AlternateContent></p>",
        choice("wp14", "<pct/>")
    );
    t.ok(8364, !supports(Drawing14) && kids(&s, supports) == ["off"]);
}

fn nesting(s: &str) -> (bool, usize) {
    let (mut d, mut max, mut valid) = (0usize, 0, true);
    for e in xml::parse(s) {
        match e {
            Event::Start(_) => {
                d += 1;
                max = max.max(d);
            }
            Event::End(_) => {
                valid &= d > 0;
                d = d.saturating_sub(1);
            }
            Event::Text(_) => valid &= d > 0,
        }
    }
    (valid && d == 0, max)
}
fn depth(e: &E<'_>) -> usize {
    1 + e.children.iter().map(depth).max().unwrap_or_default()
}
fn count(e: &E<'_>) -> usize {
    1 + usize::from(!e.text.is_empty()) + e.children.iter().map(count).sum::<usize>()
}
fn bounds(t: &mut Checks) {
    let deep = format!("{}x{}", "<a>".repeat(5000), "</a>".repeat(5000));
    let (ok, d) = nesting(&deep);
    t.eq(8365, (ok, (101..=256).contains(&d)), (true, true));
    t.ok(8366, tree(&deep).is_some_and(|e| depth(&e) <= 256));
    let wide = format!("<r>{}</r><after/>", "<c>t</c>".repeat(1000));
    // Rust stops with a parser error when the configured budget is
    // exhausted. Check both recovery and the shape of any retained tree.
    let limited = |s: &str, n| {
        parse_with(s, &|| false, None, n, supports)
            .map(|e| (e.name.to_owned(), count(&e), e.children.len()))
    };
    let low = limited(&wide, 10);
    let mut rest = vec![];
    let input = format!("<w:body>{wide}</w:body>");
    let stream = parse_with(
        &input,
        &|| false,
        Some(&mut |e| {
            rest.push(e.name.to_owned());
            Ok(())
        }),
        10,
        supports,
    );
    t.eq(
        8367,
        (
            low.is_ok_and(|(_, n, _)| (5..=10).contains(&n)),
            stream.is_ok() && rest == ["r", "after"],
        ),
        (true, true),
    );
    t.eq(8368, limited(&wide, 5000).map(|v| v.1), Ok(2001));
    t.eq(8369, limited(&wide, 0), Ok(("r".to_string(), 1, 0)));
    let declarations = |n| {
        (1..=n)
            .map(|n| format!("xmlns:p{n}='{W}' "))
            .collect::<String>()
    };
    let many = format!("<a {}><p1:x/><p1000:y/></a>", declarations(1000));
    // Probe the effective limit under exactly the same declarations.
    let probe = format!("<a {}><p64:x/><p65:y/></a>", declarations(1000));
    let bound = |s| tree(s).map(|e| e.children.iter().map(|c| c.ns).collect::<Vec<_>>());
    t.eq(
        8370,
        [bound(&many), bound(&probe)],
        [Some(vec![Word, Other]), Some(vec![Word, Other])],
    );
    let redeclare = format!(
        "<a xmlns:q='{W}' {}><b xmlns:q='{A}'><q:x/></b></a>",
        declarations(100)
    );
    t.eq(
        8371,
        tree(&redeclare).and_then(|e| e.find("x").map(|x| x.ns)),
        Some(Word),
    );
    let keys = (1..=5000).map(|i| format!("k{i}='v' ")).collect::<String>();
    let s = format!("<a {keys}/><b/>");
    let n = match xml::parse(&s).next() {
        Some(Event::Start(t)) => t.attributes().count(),
        _ => 0,
    };
    t.eq(
        8372,
        (n, tree(&s).map(|e| e.tag.attributes().count())),
        (256, Some(256)),
    );
    let attrs = "<r a='1' b='2' c='3' d='4' e='5' f='6' g='7' h='8'><c/><c/><c/></r>";
    t.eq(8373, limited(attrs, 10).map(|v| v.2), Ok(1));
    t.eq(
        8374,
        ["</x></y><a><b></a></zz></q>text<c>", "<a><b><c>"].map(|s| nesting(s).0),
        [true, true],
    );
    let events = xml::parse("lead<a>in</a>trail").collect::<Vec<_>>();
    t.ok(8375,matches!(&events[..],[Event::Start(a),Event::Text(v),Event::End("a")] if a.name=="a"&&v=="in"));
    let sample = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="{W}" xmlns:mc="{MC}" xmlns:wps="{WPS}"><w:body><w:p w:rsidR="00AB"><w:r><w:t xml:space="preserve">café &amp; 中</w:t><mc:AlternateContent><mc:Choice Requires="wps"><wps:wsp/></mc:Choice><mc:Fallback><w:pict/></mc:Fallback></mc:AlternateContent></w:r></w:p><!-- c --><![CDATA[x]]></w:body></w:document>"#
    );
    fn unbalanced(text: &str) -> bool {
        let v = tree(text);
        std::hint::black_box(v.as_ref().map(count));
        !nesting(text).0
    }
    let strings = sample
        .char_indices()
        .map(|(i, _)| &sample[..i])
        .chain([sample.as_str()]);
    t.eq(8376, strings.filter(|s| unbalanced(s)).count(), 0);
    let bytes = (0..=sample.len())
        .map(|end| crate::formats::zip::member_text(sample.as_bytes()[..end].to_vec()));
    t.eq(
        8377,
        bytes
            .filter(|text| text.as_ref().is_ok_and(|s| unbalanced(s)))
            .count(),
        0,
    );
    t.eq(
        8378,
        qualified(&tree(&sample).unwrap()),
        [
            (Word, "document"),
            (Word, "body"),
            (Word, "p"),
            (Word, "r"),
            (Word, "t"),
            (Shape, "wsp"),
        ],
    );
}

use super::super::{
    chart, draw, lines,
    model::{Block, Format, Graphic, Inline, Model},
    package::Package,
    parse, reflow,
    style::{self, Theme},
};
use crate::formats::zip::original_archive::package;
use std::io::Cursor;
fn attr<T>(s: &str, get: impl FnOnce(&E<'_>) -> T) -> T {
    let xml = format!("<a val='{s}'/>");
    get(&tree(&xml).unwrap())
}
fn int(s: &str) -> Option<i64> {
    attr(s, |e| e.n().map(i64::from))
}
pub(in crate::formats::docx) fn twip(s: &str) -> Option<i64> {
    attr(s, |e| e.pt("val").map(lines::grid))
}
pub(in crate::formats::docx) fn emu(s: &str) -> Option<i64> {
    attr(s, |e| {
        e.number("val").map(|_| lines::grid(draw::emu(e, "val")))
    })
}
pub(in crate::formats::docx) fn half(s: &str) -> Option<i64> {
    let xml = format!("<w:rPr><w:sz w:val='{s}'/></w:rPr>");
    let root = tree(&xml).unwrap();
    let mut fmt = Format {
        size: f32::NAN,
        ..Default::default()
    };
    Theme::default().character(&mut fmt, &root);
    fmt.size.is_finite().then(|| lines::grid(fmt.size))
}
pub(in crate::formats::docx) fn eighth(s: &str) -> Option<i64> {
    let xml = format!("<w:top w:val='single' w:sz='{s}'/>");
    let e = tree(&xml).unwrap();
    e.number("sz")
        .map(|_| lines::grid(Theme::default().border(&e).width))
}
fn values(t: &mut Checks) {
    t.eq(
        8379,
        ["42", " -7 ", "+3", "", "1.5", "12a", "-"].map(int),
        [Some(42), Some(-7), Some(3), None, None, None, None],
    );
    let max = 1_000_000_000_000_000_000i64;
    let mut mismatches = vec![];
    for n in 1..=30 {
        let s = "9".repeat(n);
        let expected = if n <= 18 {
            s.parse::<i64>().unwrap()
        } else {
            max
        };
        if int(&s) != Some(expected) || int(&format!("-{s}")) != Some(-expected) {
            mismatches.push(n)
        }
    }
    t.eq(
        8380,
        (
            mismatches.len(),
            int("1000000000000000001"),
            int("999999999999999999"),
        ),
        (0, Some(max), Some(max - 1)),
    );
    let s = "9".repeat(40);
    t.eq(
        8381,
        [int(&s), int(&format!("-{s}"))],
        [Some(max), Some(-max)],
    );
    t.eq(
        8382,
        [
            "1.5", "-.25", "3", "1e3", "2.5E-1", "", ".", "abc", "1.5pt", "NaN", "INF",
        ]
        .map(chart::number),
        [
            Some(1.5),
            Some(-0.25),
            Some(3.),
            Some(1000.),
            Some(0.25),
            None,
            None,
            None,
            None,
            None,
            None,
        ],
    );
    let huge = "9".repeat(500);
    t.ok(
        8383,
        [
            "1e999999",
            "-1e400",
            &huge,
            &format!("0.{huge}"),
            "1e-999999",
        ]
        .iter()
        .all(|s| chart::number(s).is_none_or(f64::is_finite)),
    );
    t.ok(
        8384,
        tree("<a/>").unwrap().on()
            && ["1", "true", "on", "0", "false", " OFF "].map(|s| attr(s, |e| e.on()))
                == [true, true, true, false, false, false],
    );
    t.eq(
        8385,
        ["FF0000", "#000000", "auto", "FFF", "GG0000"].map(style::rgb),
        [
            Some([255, 0, 0, 255]),
            Some([0, 0, 0, 255]),
            None,
            None,
            None,
        ],
    );
    const PT: i64 = 1280;
    const IN: i64 = 72 * PT;
    t.eq(
        8386,
        [
            twip("1440"),
            twip("-20"),
            half("24"),
            eighth("8"),
            emu("914400"),
            emu("12700"),
        ],
        [IN, -PT, 12 * PT, PT, IN, PT].map(Some),
    );
    // In Rust a measure is read at its use site, e.g. a paragraph
    // indent (twips), a run size (half points) or a drawing extent.
    t.eq(
        8387,
        [
            "1in",
            "72pt",
            "2.54cm",
            "25.4mm",
            "6pc",
            " 12 pt ",
            "12",
            "12furlongs",
            "pt",
        ]
        .map(twip),
        [
            Some(IN),
            Some(IN),
            Some(IN),
            Some(IN),
            Some(IN),
            Some(12 * PT),
            None,
            None,
            None,
        ],
    );
    t.eq(
        8388,
        [
            twip("1in"),
            emu("1in"),
            half("12pt"),
            twip("720.5"),
            twip("wide"),
            emu(""),
        ],
        [
            Some(IN),
            Some(IN),
            Some(12 * PT),
            Some(720 * 64 + 32),
            None,
            None,
        ],
    );
    let s = "9".repeat(30);
    t.ok(
        8389,
        [
            twip(&s),
            emu(&s),
            half(&format!("-{s}")),
            twip("1e300in"),
            eighth(&s),
        ]
        .into_iter()
        .all(|n| n.is_some_and(|n| n.unsigned_abs() <= 1 << 40)),
    );
    t.eq(
        8390,
        ["50000", "50%", "-12.5%", "%", "half"].map(int),
        [Some(50000), Some(50000), Some(-12500), None, None],
    );
    let width = |s: &str| {
        let xml = format!("<w:tblW w:type='pct' w:w='{s}'/>");
        let w = parse::width(tree(&xml).as_ref());
        (w < 0.).then(|| (-5000. * w).round() as i32)
    };
    t.eq(
        8391,
        ["2500", "50%", "100%", "wide"].map(width),
        [Some(2500), Some(2500), Some(5000), None],
    );
}
pub(in crate::formats::docx) fn read(s: &str) -> Option<Model> {
    let zip = package(&[("word/document.xml", s)]);
    let pkg = Package::read(Cursor::new(zip), &|| false).ok()?;
    parse::document(&pkg, &|_, _, _| None, &|| false).ok()
}
pub(in crate::formats::docx) fn document(s: &str) -> String {
    format!(
        "<w:document xmlns:w='{W}' xmlns:mc='{MC}' xmlns:wps='{WPS}' xmlns:a='{A}'><w:p>outside the body</w:p><w:body>{s}</w:body><w:p>after the body</w:p></w:document>"
    )
}
fn handoff(t: &mut Checks) {
    let table = format!("<w:tbl><w:tr><w:tc>{DOC}{DOC}</w:tc><w:tc>{DOC}</w:tc></w:tr></w:tbl>");
    let textbox = format!(
        "<w:p><w:r><w:drawing><wps:txbx><w:txbxContent>{DOC}{DOC}</w:txbxContent></wps:txbx><a:p/></w:drawing></w:r></w:p>"
    );
    let alternate = format!(
        "<mc:AlternateContent><mc:Choice Requires='wps'>{DOC}{DOC}</mc:Choice><mc:Fallback>{DOC}{DOC}{DOC}</mc:Fallback></mc:AlternateContent>"
    );
    // Source lines are the model's reflow-to-page ordinals. Each fixture
    // ends with a paragraph, so its ordinal plus one is the total.
    let n = |s: &str| {
        read(s)
            .and_then(|m| m.blocks.last().map(|b| b.line() + 1))
            .unwrap_or(0)
    };
    t.eq(
        8392,
        [n(&document(&DOC.repeat(3))), n(&document("")), n(DOC)],
        [3, 0, 0],
    );
    for (id, inside, want) in [
        (8393, &table, 5),
        (8394, &textbox, 3),
        (8395, &alternate, 4),
    ] {
        t.eq(id, n(&document(&format!("{DOC}{inside}{DOC}"))), want);
    }
    let inner = format!(
        "<w:sdt><w:sdtPr><w:p/></w:sdtPr><w:sdtContent>{DOC}</w:sdtContent></w:sdt><w:del>{DOC}</w:del><w:customXml>{DOC}</w:customXml>"
    );
    t.eq(8396, n(&document(&inner)), 2);
    let skip = |name: &str| {
        let src = document(&format!("<{name}>{DOC}</{name}>"));
        reflow::read(&src, &|| false)
            .unwrap()
            .body
            .text()
            .is_empty()
    };
    t.eq(
        8397,
        (
            [
                "w:txbxContent",
                "w:drawing",
                "w:pict",
                "w:object",
                "mc:Fallback",
                "w:del",
                "w:moveFrom",
            ]
            .map(skip),
            ["w:p", "w:tbl", "w:sdtContent", "mc:Choice", "a:txbxContent"].map(skip),
        ),
        ([true; 7], [false; 5]),
    );
    let s =
        format!("<w:document xmlns:w='{W}'><w:body>{DOC}{table}{textbox}</w:body></w:document>");
    let results = (0..=s.len()).map(|i| n(&s[..i])).collect::<Vec<_>>();
    t.ok(8398, results.iter().all(|&n| i64::try_from(n).is_ok()));
    let rels = format!(
        "<Relationships><Relationship Id='local' Type='{R}/image' Target='media/a.png'/><Relationship Id='web' Type='{R}/image' Target='http://x' TargetMode='External'/></Relationships>"
    );
    let zip = package(&[
        ("word/document.xml", "<w:document/>"),
        ("word/_rels/document.xml.rels", &rels),
        ("word/media/a.png", ""),
    ]);
    let pkg = Package::read(Cursor::new(zip), &|| false).unwrap();
    t.ok(
        8399,
        Package::default().link("", "rId1").is_none()
            && pkg.link(&pkg.main, "local") == Some("word/media/a.png")
            && pkg.link(&pkg.main, "web").is_none(),
    );
    let empty = |kind: &str| {
        let s = document(&format!(
            "<w:p><w:r><w:{kind}><anything><at all='1'/></anything></w:{kind}></w:r></w:p>"
        ));
        let m = read(&s).unwrap();
        let Block::Para(p) = &m.blocks[0] else {
            unreachable!()
        };
        let is_empty = p.runs.iter().all(
            |r| matches!(&r.content,Inline::Object(o) if matches!(o.graphic,Graphic::Placeholder)),
        );
        (is_empty, !m.warnings.is_empty())
    };
    t.eq(
        8400,
        (empty("drawing"), empty("pict")),
        ((true, true), (true, true)),
    );
}
