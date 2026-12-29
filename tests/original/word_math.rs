//! DocxMathSpec. Rust combines parsing with box composition. Inspect the
//! resulting glyphs, paths and baseline using the original probe font.
//! Constructs built directly as MathNode in the reference enter through
//! their OMML equivalents here. Keep normal and display mode distinct.
use super::super::{
    original_word_model::objects as model_objects,
    original_word_shape::shape_font::{math as probe, mock},
    package::Package,
    parse,
};
use super::*;
use crate::{
    original::Checks,
    vector::{Kind, Verb, font::Face},
};
const CASES: &str = include_str!("../data/docx/omml.xml");
const EM: f32 = 12.;
const AXIS: f32 = 0.26 * EM;
const X_HEIGHT: f32 = 0.45 * EM;
const RULE: f32 = 0.055 * EM;

fn run_text(s: &str) -> String {
    format!("<m:r><m:t>{s}</m:t></m:r>")
}
fn frac(kind: &str, num: &str, den: &str) -> String {
    format!(
        "<m:f><m:fPr><m:type m:val='{kind}'/></m:fPr><m:num>{num}</m:num><m:den>{den}</m:den></m:f>"
    )
}
fn fraction(a: &str, b: &str) -> String {
    frac("bar", &run_text(a), &run_text(b))
}
fn sup(a: &str, b: &str) -> String {
    format!("<m:sSup><m:e>{a}</m:e><m:sup>{b}</m:sup></m:sSup>")
}
fn radical(body: &str, degree: &str) -> String {
    let hide = usize::from(degree.is_empty());
    format!(
        "<m:rad><m:radPr><m:degHide m:val='{hide}'/></m:radPr><m:deg>{degree}</m:deg><m:e>{body}</m:e></m:rad>"
    )
}
fn limits(loc: &str, op: &str, sub: &str, sup: &str, body: &str) -> String {
    format!(
        "<m:nary><m:naryPr><m:chr m:val='{op}'/><m:limLoc m:val='{loc}'/></m:naryPr><m:sub>{sub}</m:sub><m:sup>{sup}</m:sup><m:e>{body}</m:e></m:nary>"
    )
}
fn group(inner: &str, display: bool) -> String {
    let s = format!("<m:oMath>{inner}</m:oMath>");
    if display {
        format!("<m:oMathPara>{s}</m:oMathPara>")
    } else {
        s
    }
}
fn near(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}
struct Drawn {
    ch: char,
    x: f32,
    y: f32,
    em: f32,
    w: f32,
    font: Arc<Font>,
}
impl Drawn {
    fn mid(&self) -> f32 {
        self.x + self.w * 0.5
    }
    fn end(&self) -> f32 {
        self.x + self.w
    }
    fn letter(&self) -> char {
        // Name a glyph by its source character for geometric checks.
        // Alphabet and style checks use the unmodified scalar in ch.
        match self.ch {
            '𝑎'..='𝑧' => char::from_u32('a' as u32 + self.ch as u32 - '𝑎' as u32).unwrap(),
            '𝐴'..='𝑍' => char::from_u32('A' as u32 + self.ch as u32 - '𝐴' as u32).unwrap(),
            'ℎ' => 'h',
            '𝜋' => 'π',
            '−' => '-',
            c => c,
        }
    }
}
struct Equation {
    width: f32,
    height: f32,
    base: f32,
    align: Option<Align>,
    ink: Vec<Drawn>,
    paths: Vec<Rect>,
    finite: bool,
}
impl Equation {
    fn from(o: &Object) -> Self {
        let Graphic::Equation(align) = &o.graphic else {
            panic!("missing equation")
        };
        let mut out = Self {
            width: o.w,
            height: o.h,
            base: o.h - o.descent,
            align: *align,
            ink: vec![],
            paths: vec![],
            finite: [o.w, o.h, o.descent].iter().all(|v| v.is_finite()),
        };
        for it in &o.boxes {
            out.finite &= it.m.valid();
            match &it.op {
                Op::Text(font, gs, _) => {
                    let mut x = 0.;
                    for g in gs.iter() {
                        let p = it.m.map(Point::new(x, 0.));
                        let w = g.width();
                        out.ink.push(Drawn {
                            ch: g.ch,
                            x: p.x,
                            y: p.y,
                            em: font.fmt.size,
                            w,
                            font: font.clone(),
                        });
                        out.finite &= p.valid() && w.is_finite() && font.fmt.size.is_finite();
                        x += w;
                    }
                }
                Op::Fill(r, _) => out.paths.push(r.map(it.m)),
                Op::Object(o) => {
                    if let Graphic::Shape(nodes) = &o.graphic {
                        for n in nodes.iter() {
                            let m = it.m * n.m;
                            out.finite &= m.valid();
                            if let Kind::Fill(path, ..) | Kind::Stroke(path, ..) = &n.op {
                                out.finite &= path.0.iter().all(|v| match v {
                                    Verb::Move(p) | Verb::Line(p) => p.valid(),
                                    Verb::Cubic(p, q, r) => p.valid() && q.valid() && r.valid(),
                                    Verb::Close => true,
                                });
                                if let Some(r) = path.map(m).bounds() {
                                    out.paths.push(r)
                                }
                            }
                        }
                    }
                }
                _ => (),
            }
        }
        out.finite &= out
            .paths
            .iter()
            .copied()
            .flat_map(Rect::corners)
            .all(|p| p.valid());
        out
    }
    fn valid(&self) -> bool {
        self.width > 0.
            && self.height > 0.
            && (0. ..=self.height).contains(&self.base)
            && self.finite
            && (!self.ink.is_empty() || !self.paths.is_empty())
    }
    fn text(&self) -> String {
        self.ink.iter().map(Drawn::letter).collect()
    }
    fn glyph(&self, c: char) -> Option<&Drawn> {
        self.ink.iter().find(|g| g.letter() == c)
    }
    fn aligned(&self) -> bool {
        let signs = self.ink.iter().filter(|g| g.ch == '=').collect::<Vec<_>>();
        matches!(&signs[..],[a,b] if near(a.x,b.x,0.01)&&a.y<b.y) && self.glyph('&').is_none()
    }
}
fn with_face(e: &E<'_>, face: Arc<Face>) -> Equation {
    let pkg = Package::default();
    let resolve = |_: &str, _: bool, _: bool| Some(face.clone());
    let mut sheet = Sheet::new(&pkg, None, &resolve);
    let f = sheet.font(Format {
        size: EM,
        ..Default::default()
    });
    Equation::from(&objects::parse(
        e,
        "",
        &pkg,
        &mut Default::default(),
        &mut sheet,
        &f,
    ))
}
fn element(e: &E<'_>) -> Equation {
    with_face(e, probe())
}
fn xml(s: &str) -> Equation {
    element(&node::tree(s).unwrap())
}
fn display(s: &str) -> Equation {
    xml(&group(s, true))
}
fn inline(s: &str) -> Equation {
    xml(&group(s, false))
}

type Requests = Vec<(String, bool, bool)>;
fn document(s: &str, settings: &str) -> Result<(Model, Requests)> {
    let source = crate::formats::zip::original_archive::package(&[
        ("word/document.xml", s),
        ("word/settings.xml", settings),
    ]);
    let pkg = Package::read(std::io::Cursor::new(source), &|| false)?;
    let names = std::cell::RefCell::new(vec![]);
    let m = parse::document(
        &pkg,
        &|n, b, i| {
            names.borrow_mut().push((n.to_string(), b, i));
            Some(probe())
        },
        &|| false,
    )?;
    Ok((m, names.into_inner()))
}
fn body(content: &str) -> String {
    format!("<w:document><w:body><w:p>{content}</w:p></w:body></w:document>")
}
pub(crate) fn run(t: &mut Checks) {
    constructs(t);
    fixture(t);
    metrics(t);
    more_geometry(t);
    bounds(t);
    model(t);
}

fn constructs(t: &mut Checks) {
    let root = node::tree(CASES).unwrap();
    let case = |name| root.child(name).unwrap().child("oMath").unwrap();
    let empty = "<w:document><w:body><w:p xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'/></w:body></w:document>";
    t.ok(
        10247,
        document(empty, "")
            .is_ok_and(|(m, _)| model_objects(&m).is_empty() && m.warnings.is_empty()),
    );
    let x = run_text("x");
    let single = inline(&x);
    let right = xml(&format!(
        "<m:oMathPara><m:oMathParaPr><m:jc m:val='right'/></m:oMathParaPr>{}</m:oMathPara>",
        group(&x, false)
    ));
    t.eq(
        10248,
        (
            single.align,
            right.align,
            display(&x).align,
            single.ink[0].font.fmt.family.as_ref(),
        ),
        (
            None,
            Some(Align::Right),
            Some(Align::Center),
            "Cambria Math",
        ),
    );
    let multi = xml(
        "<m:oMathPara><m:oMath><m:r><m:t>a&amp;=1</m:t></m:r></m:oMath><m:oMath><m:r><m:t>b&amp;=2</m:t></m:r></m:oMath></m:oMathPara>",
    );
    t.eq(
        10249,
        (multi.text(), multi.aligned()),
        ("a=1b=2".into(), true),
    );
    let styled = element(case("runs"));
    let g = &styled.ink;
    t.ok(
        10250,
        g.len() == 10
            && g[0].ch == 'ℝ'
            && g[0].font.fmt.color == [255, 0, 0, 255]
            && g[1..5]
                .iter()
                .all(|a| a.font.fmt.family.as_ref() == "Liberation Serif" && a.font.fmt.style.bold)
            && g[5..8].iter().map(|a| a.ch).eq("a+b".chars())
            && g[8].ch == '𝒗'
            && g[9].ch == 'd',
    );
    let fragments =
        ["bar", "skw", "lin", "noBar"].map(|kind| frac(kind, &run_text("1"), &run_text("2")));
    let kinds = inline(&fragments.concat());
    let [bar, skew, linear, plain] = fragments.map(|s| inline(&s));
    t.ok(
        10251,
        kinds.text() == "12121/212"
            && bar.paths.len() == 1
            && skew.paths.len() == 1
            && skew.paths[0].h > bar.paths[0].h
            && linear.text() == "1/2"
            && plain.paths.is_empty()
            && plain.ink[0].y < plain.ink[1].y,
    );
    let parts = case("scripts")
        .children
        .iter()
        .map(element)
        .collect::<Vec<_>>();
    t.ok(
        10252,
        matches!(&parts[..],[x,y,sup,sub,both,pre]
        if x.text()=="x"&&y.text()=="3y"&&x.paths.len()==1&&y.paths.len()==1
        &&sup.text()=="a2"&&sup.ink[1].y<sup.base&&sub.text()=="ak"&&sub.ink[1].y>sub.base
        &&both.text()=="aji"&&both.ink[1].y<both.ink[2].y&&pre.text()=="mnC"
        &&pre.ink[..2].iter().all(|g|g.x<pre.ink[2].x)),
    );
    let ary = element(case("nary"));
    t.ok(
        10253,
        ary.text() == "∫x∑nk"
            && ary.ink[3].y < ary.ink[2].y
            && near(ary.ink[3].mid(), ary.ink[2].mid(), 0.1),
    );
    let delims = case("delimiters")
        .children
        .iter()
        .map(element)
        .collect::<Vec<_>>();
    t.ok(
        10254,
        matches!(&delims[..],[a,b] if a.text()=="(x)"&&b.text()=="{a,b"),
    );
    let matrix = element(case("matrix"));
    t.ok(
        10255,
        matrix.text() == "123"
            && matrix
                .ink
                .windows(2)
                .all(|p| near(p[1].x - p[0].end(), 12., 0.05)),
    );
    let eq = element(case("alignment"));
    t.eq(10256, (eq.text(), eq.aligned()), ("x=1y=2".into(), true));
    let dec = case("decorations")
        .children
        .iter()
        .map(element)
        .collect::<Vec<_>>();
    t.ok(
        10257,
        matches!(&dec[..],[acc,bar,border,box_,function,low,high,brace,phantom]
        if acc.text().contains('x')&&(!acc.paths.is_empty()||acc.ink.len()==2)
        &&bar.paths.first().is_some_and(|r|r.y>bar.base)
        &&border.paths.iter().any(|r|r.h<1.&&r.y<border.base)&&box_.text()=="w"
        &&function.text()=="sinx"&&low.glyph('n').is_some_and(|g|g.y>low.base)
        &&high.glyph('d').is_some_and(|g|g.y<high.base)&&brace.text().contains("a+b")
        &&phantom.ink.is_empty()&&phantom.base==0.),
    );
    let settings = "<w:settings><m:mathPr><m:mathFont m:val='STIX Two Math'/><m:dispDef m:val='0'/><m:brkBin m:val='after'/></m:mathPr></w:settings>";
    let (m, names) = document(&body(&group(&x, false)), settings).unwrap();
    t.eq(
        10258,
        (
            names.iter().any(|(name, _, _)| name == "STIX Two Math"),
            m.warnings.len(),
        ),
        (true, 2),
    );
    let alpha = |kind: &str, c: char| {
        inline(&format!(
            "<m:r><m:rPr><m:scr m:val='{kind}'/></m:rPr><m:t>{c}</m:t></m:r>"
        ))
        .ink
        .first()
        .map(|g| g.ch)
    };
    t.eq(
        10259,
        [
            alphabet('h', false, true),
            alpha("double-struck", 'R'),
            alpha("script", 'L'),
            alpha("fraktur", 'C'),
            alphabet('π', false, true),
        ],
        ['ℎ', 'ℝ', 'ℒ', 'ℭ', '𝜋'].map(Some),
    );
}
fn fixture(t: &mut Checks) {
    let start = CASES.find("<w:document ").unwrap();
    let (m, _) = document(CASES[start..].split("</cases>").next().unwrap(), "").unwrap();
    let eqs = model_objects(&m);
    t.eq(
        10260,
        (
            eqs.len(),
            eqs.iter()
                .all(|o| matches!(o.graphic, Graphic::Equation(_))),
            m.warnings.is_empty(),
        ),
        (4, true, true),
    );
    let data = node::tree(CASES).unwrap();
    let v = data
        .find("body")
        .unwrap()
        .all("p")
        .map(|p| element(&p.children[0]))
        .collect::<Vec<_>>();
    let [a, b, c, d] = &v[..] else {
        panic!("expected four formulae")
    };
    t.ok(
        10261,
        a.align.is_some()
            && a.text() == "x=-b±b2-4ac2a"
            && a.paths.len() == 2
            && a.ink[6].y < a.ink[5].y
            && a.ink.last().unwrap().y > a.base,
    );
    let g = &b.ink;
    let after = b.text().replace(' ', "");
    let stack = matches!((g.first(),b.glyph('n'),b.glyph('k')),(Some(op),Some(upper),Some(lower)) if upper.y<op.y&&lower.y>op.y);
    let side = matches!((b.glyph('∫'),b.glyph('0')),(Some(op),Some(zero)) if zero.x>=op.end());
    t.ok(
        10262,
        b.align.is_some() && after == "∑nk=1a2k=∫10f(x)dx" && stack && side,
    );
    let s = c.text().replace(' ', "");
    t.ok(10263,c.align.is_some()&&s=="A=abcd,3x+1"&&c.paths.len()>=3
        &&matches!((c.glyph('a'),c.glyph('b'),c.glyph('c'),c.glyph('d'),c.glyph('3')),(Some(a),Some(b),Some(low),Some(d),Some(index)) if a.y==b.y&&a.y<low.y&&low.y==d.y&&index.em<EM));
    t.ok(
        10264,
        d.align.is_none() && d.text() == "eiπ+1=0" && d.ink[1].y < d.ink[0].y,
    );
    t.ok(10265, v.iter().all(Equation::valid));
}

fn measured(s: &str) -> MathBox {
    let pkg = Package::default();
    let mut sheet = Sheet::new(&pkg, None, &|_, _, _| Some(probe()));
    let font = sheet.font(Format {
        size: EM,
        ..Default::default()
    });
    // For a zero-sized result inspect the math box, before allocating
    // a minimum one-point hit target for an inline object.
    compose(&node::tree(&group(s, true)).unwrap(), &mut sheet, &font)
}
fn parens(content: &str, shape: &str) -> String {
    format!(
        "<m:d><m:dPr><m:begChr m:val='('/><m:endChr m:val=')'/><m:sepChr m:val=''/><m:shp m:val='{shape}'/></m:dPr><m:e>{content}</m:e></m:d>"
    )
}
fn metrics(t: &mut Checks) {
    let s = group(&fraction("g", "b"), true);
    let root = node::tree(&s).unwrap();
    let null = with_face(&root, mock("Empty", &[]));
    let f = element(&root);
    let axis = |e: &Equation| e.paths.first().map(|r| e.base - r.y - r.h / 2.);
    t.ok(
        10266,
        axis(&f).is_some_and(|x| near(x, AXIS, 0.01))
            && axis(&null).is_some_and(|x| near(x, 0.25 * EM, 0.01)),
    );
    let mix = display(&[run_text("a+b="), fraction("1", "2"), run_text("+c")].concat());
    let main = mix
        .ink
        .iter()
        .filter(|g| !matches!(g.ch, '1' | '2'))
        .collect::<Vec<_>>();
    t.ok(
        10267,
        main.len() >= 6 && main.iter().all(|g| near(mix.base, g.y, 1e-4)),
    );
    t.ok(
        10268,
        matches!((&f.paths[..],&f.ink[..]),([bar],[num,den])
        if near(bar.y+bar.h/2.,f.base-AXIS,0.01)
        &&bar.y-(num.y+0.20*num.em)>=3.*RULE-0.02&&den.y-0.70*den.em-bar.bottom()>=3.*RULE-0.02),
    );
    let frac_ab = fraction("a", "b");
    t.ok(10269, display(&frac_ab).height > inline(&frac_ab).height);
    let script = display(&format!(
        "<m:sSubSup><m:e>{}</m:e><m:sub>{}</m:sub><m:sup>{}</m:sup></m:sSubSup>",
        run_text("a"),
        run_text("b"),
        run_text("g")
    ));
    t.ok(
        10270,
        if let [_, u, d] = &script.ink[..] {
            let high = script.base - (u.y + 0.20 * u.em);
            let low = script.base - (d.y - 0.70 * d.em);
            high >= 0.25 * X_HEIGHT - 0.02
                && low <= 0.80 * X_HEIGHT + 0.02
                && high - low >= 4. * RULE - 0.02
                && near(u.em, 8.4, 0.6)
                && near(d.em, 8.4, 0.6)
        } else {
            false
        },
    );
    let x = run_text("x");
    let nested = display(&sup(&x, &sup(&run_text("y"), &run_text("z"))));
    let x2 = sup(&x, &run_text("2"));
    let raise = |e: Equation| match &e.ink[..] {
        [b, u] => b.y - u.y,
        _ => -1.,
    };
    let cramped = raise(display(&radical(&x2, "")));
    t.ok(
        10271,
        nested.ink.len() == 3
            && near(nested.ink[2].em, 6., 0.6)
            && raise(display(&x2)) > cramped
            && cramped > 0.,
    );
    let cols = ["left", "center", "right"]
        .map(|just| {
            format!("<m:mc><m:mcPr><m:count m:val='1'/><m:mcJc m:val='{just}'/></m:mcPr></m:mc>")
        })
        .concat();
    let row = |vs: [&str; 3]| {
        format!(
            "<m:mr>{}</m:mr>",
            vs.map(|v| format!("<m:e>{}</m:e>", run_text(v))).concat()
        )
    };
    let matrix = display(&format!(
        "<m:m><m:mPr><m:mcs>{cols}</m:mcs></m:mPr>{}{}</m:m>",
        row(["a", "b", "c"]),
        row(["www", "mmm", "www"])
    ));
    let g = matrix.ink;
    t.ok(
        10272,
        g.len() == 12
            && near(g[0].x, g[3].x, 0.05)
            && near(g[1].mid(), (g[6].x + g[8].end()) / 2., 0.05)
            && near(g[2].end(), g[11].end(), 0.05),
    );
    let small = display(&parens(&x, "centered"));
    let tall = display(&parens(
        &frac("bar", &run_text("a"), &fraction("b", "c")),
        "centered",
    ));
    let sides = tall.paths.iter().filter(|r| r.h > 15.).collect::<Vec<_>>();
    let top = tall
        .ink
        .iter()
        .map(|g| g.y - 0.45 * g.em)
        .fold(f32::INFINITY, f32::min);
    let bottom = tall
        .ink
        .iter()
        .map(|g| g.y)
        .fold(f32::NEG_INFINITY, f32::max);
    t.ok(
        10273,
        tall.height > small.height
            && sides.len() == 2
            && sides.iter().all(|r| {
                r.y <= top && r.bottom() >= bottom && near(r.y + r.h / 2., tall.base - AXIS, 0.15)
            }),
    );
    let pairs = [
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('|', '|'),
        ('‖', '‖'),
        ('⌈', '⌉'),
        ('⌊', '⌋'),
        ('⟨', '⟩'),
        ('/', '\\'),
    ];
    t.eq(10274,pairs.map(|(l,r)|display(&format!("<m:d><m:dPr><m:begChr m:val='{l}'/><m:endChr m:val='{r}'/><m:sepChr m:val='|'/></m:dPr><m:e>{frac_ab}</m:e><m:e>{frac_ab}</m:e></m:d>")).valid()),[true;9]);
    let root = display(&radical(&x2, &run_text("3")));
    t.ok(10275,matches!((&root.paths[..],&root.ink[..]),([shape],[degree,x,two]) if shape.y<(x.y-0.45*x.em).min(two.y-0.7*two.em)
        &&shape.bottom()>=x.y&&shape.right()>two.end()&&degree.x<x.x&&degree.y<shape.bottom()&&degree.em<x.em));
    let [a, b] = ["undOvr", "subSup"].map(|loc| {
        display(&limits(
            loc,
            "∑",
            &run_text("k"),
            &run_text("n"),
            &run_text("a"),
        ))
    });
    t.ok(10276,matches!((&a.ink[..],&b.ink[..]),([op,u,d,_],[op2,v,w,_]) if u.y<op.y&&d.y>op.y&&near(u.mid(),op.mid(),0.1)&&near(d.mid(),op.mid(),0.1)&&v.x>=op2.end()&&w.x>=op2.end()&&v.y<w.y&&a.height>b.height));
    let eq = display(&format!(
        "<m:eqArr><m:e>{}</m:e><m:e>{}</m:e></m:eqArr>",
        run_text("x&amp;=1"),
        run_text("www&amp;=2")
    ));
    t.ok(10277, eq.aligned());
    let w = |s| grid(display(&run_text(s)).width);
    let bin = w("a+b") - w("ab") - w("+");
    let rel = w("a=b") - w("ab") - w("=");
    let script = display(&sup(&x, &run_text("a+b")));
    t.ok(
        10278,
        bin > 0
            && rel > bin
            && w("-b") == w("-") + w("b")
            && matches!(&script.ink[..],[_,a,p,_] if near(p.x,a.end(),0.01))
            && inline(&run_text("a+b")).width
                > inline(&run_text("ab")).width + inline(&run_text("+")).width,
    );
}

fn phantom(zero_width: bool, zero_height: bool, text: &str) -> String {
    let w = usize::from(zero_width);
    let h = usize::from(zero_height);
    format!(
        "<m:phant><m:phantPr><m:show m:val='0'/><m:zeroWid m:val='{w}'/><m:zeroAsc m:val='{h}'/><m:zeroDesc m:val='{h}'/></m:phantPr><m:e>{}</m:e></m:phant>",
        run_text(text)
    )
}
fn available(s: &str, width: f32) -> (f32, f32, bool) {
    let b = body(&group(&run_text(s), true));
    let (mut m, _) = document(&b, "").unwrap();
    let section = &mut m.sections[0];
    section.w = width + 144.;
    section.cols = vec![(width, 0.)];
    let mut flow = layout::Flow::new(&m, Default::default(), 48 << 20, &|| false);
    let page = flow.page(0).unwrap().0;
    let boxes = page
        .items
        .iter()
        .filter_map(|it| match &it.op {
            Op::Object(o) => Some(Rect::new(0., 0., o.w, o.h).map(it.m)),
            _ => None,
        })
        .reduce(Rect::union)
        .unwrap();
    let scene = paint::scene(&page, None, &|_, _, _| None, &|| false, None).unwrap();
    (
        boxes.w,
        boxes.h,
        !m.warnings.is_empty() || !scene.warnings.is_empty(),
    )
}
fn more_geometry(t: &mut Checks) {
    let decorate = |kind: &str, props: &str, s: &str| {
        format!(
            "<m:{kind}><m:{kind}Pr>{props}</m:{kind}Pr><m:e>{}</m:e></m:{kind}>",
            run_text(s)
        )
    };
    let acc = display(
        &[
            ('\u{302}', "abc"),
            ('\u{303}', "xyz"),
            ('\u{20d7}', "v"),
            ('\u{308}', "x"),
        ]
        .map(|(c, s)| decorate("acc", &format!("<m:chr m:val='{c}'/>"), s))
        .concat(),
    );
    let bar = display(
        &[
            decorate("bar", "<m:pos m:val='top'/>", "x"),
            decorate("bar", "<m:pos m:val='bot'/>", "y"),
        ]
        .concat(),
    );
    let group = display(
        &[
            ("limUpp", "⏞", "top", "a+b", "n"),
            ("limLow", "⏟", "bot", "c+d", "m"),
        ]
        .map(|(kind, sign, pos, s, label)| {
            let brace = decorate(
                "groupChr",
                &format!("<m:chr m:val='{sign}'/><m:pos m:val='{pos}'/>"),
                s,
            );
            format!(
                "<m:{kind}><m:e>{brace}</m:e><m:lim>{}</m:lim></m:{kind}>",
                run_text(label)
            )
        })
        .concat(),
    );
    let one = display(&decorate("borderBox", "", "x"));
    let two = display(&decorate(
        "borderBox",
        "<m:hideTop/><m:hideBot/><m:strikeBLTR/>",
        "x",
    ));
    let function = display(&format!(
        "<m:func><m:fName>{}</m:fName><m:e>{}</m:e></m:func>",
        run_text("sin"),
        run_text("x")
    ));
    let pre = display(&format!(
        "<m:sPre><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e>{}</m:e></m:sPre>",
        run_text("n"),
        run_text("m"),
        run_text("C")
    ));
    let keep = measured(&phantom(false, false, "xyz"));
    let hide = measured(&phantom(true, false, "xyz"));
    let reference = measured(&run_text("xyz"));
    t.eq(
        10279,
        (
            [&acc, &bar, &group, &one, &two, &function, &pre]
                .into_iter()
                .all(Equation::valid),
            one.paths.len(),
            two.paths.len(),
            function
                .ink
                .iter()
                .take(3)
                .map(|g| g.ch)
                .collect::<String>(),
            matches!(&pre.ink[..],[u,d,b] if u.x<b.x&&d.x<b.x),
            keep.width == reference.width && keep.body.is_empty(),
            hide.width == 0. && hide.body.is_empty(),
        ),
        (true, 4, 3, "sin".into(), true, true, true),
    );
    let long = "a+b+c+d=e+f+g+h";
    let wide = available(long, 500.);
    let narrow = available(long, wide.0 / 2.);
    let overflow = available("abcdefghijklmnop", 20.);
    t.eq(
        10280,
        (
            narrow.1 > wide.1,
            narrow.0 < wide.0,
            overflow.2,
            overflow.0 > 20.,
        ),
        (true, true, true, true),
    );
    let [skew, linear, no] = [("skw", "a", "b"), ("lin", "a", "b"), ("noBar", "n", "k")]
        .map(|(kind, a, b)| display(&frac(kind, &run_text(a), &run_text(b))));
    t.ok(
        10281,
        [&skew, &linear, &no].into_iter().all(Equation::valid)
            && skew.paths.len() == 1
            && no.paths.is_empty()
            && no.height > linear.height,
    );
    let asym = sup(&run_text("x"), &sup(&run_text("a"), &run_text("b")));
    let [centred, matched] = ["centered", "match"].map(|shape| display(&parens(&asym, shape)));
    t.ok(10282, matched.height < centred.height && matched.valid());
    let a = measured(&phantom(false, false, "g"));
    let b = measured(&phantom(false, true, "g"));
    t.ok(
        10283,
        a.width == b.width && b.height() == 0. && b.above == 0. && b.body.is_empty(),
    );
    let r =
        inline("<w:del><m:r><m:t>old</m:t></m:r></w:del><w:ins><m:r><m:t>new</m:t></m:r></w:ins>");
    t.eq(10284, r.text(), "new");
}

fn parsed(e: &str) -> Result<(Equation, Vec<String>)> {
    let (m, _) = document(&body(e), "")?;
    let q = Equation::from(model_objects(&m).first().ok_or("no equation")?);
    Ok((q, m.warnings))
}
fn nested(t: &mut Checks) {
    let deep = format!(
        "{}{}{}",
        "<m:box><m:e>".repeat(48),
        run_text("x"),
        "</m:e></m:box>".repeat(48)
    );
    let parsed = parsed(&group(&deep, false)).map(|(_, notes)| !notes.is_empty());
    // Bypass XML depth rejection for the separate direct-layout half.
    let mut n = node::tree("<m:r><m:t>x</m:t></m:r>").unwrap();
    for _ in 0..48 {
        let mut parent = node::tree("<m:box><m:e/></m:box>").unwrap();
        parent.children[0].children.push(n);
        n = parent;
    }
    let mut e = node::tree("<m:oMath/>").unwrap();
    e.children.push(n);
    let mut sheet = Sheet::new(&Package::default(), None, &|_, _, _| Some(probe()));
    let font = sheet.font(Format {
        size: EM,
        ..Default::default()
    });
    let d = compose(&e, &mut sheet, &font);
    t.eq(
        10285,
        (parsed, d.width, d.height(), d.above),
        (Ok(true), 0., 0., 0.),
    );
}
/// The reference tree is a DAG with 30 distinct fractions but over two
/// billion expanded nodes. The XML representation is strict. Expand its
/// depth-first prefix, keeping a full 30-level left spine. Materialize
/// at least one full work budget of *reachable* fractions. Later branches
/// can never be read because even the wrappers consume work.
fn binary(t: &mut Checks) {
    fn emit(s: &mut String, height: usize, depth: usize, remaining: &mut usize, spine: bool) {
        if height == 0 {
            s.push_str("<m:r><m:t>x</m:t></m:r>");
            return;
        }
        if *remaining == 0 || depth > MATH_DEPTH && !spine {
            return;
        }
        if depth <= MATH_DEPTH {
            *remaining -= 1;
        }
        s.push_str("<m:f><m:num>");
        emit(s, height - 1, depth + 2, remaining, spine);
        s.push_str("</m:num><m:den>");
        emit(s, height - 1, depth + 2, remaining, false);
        s.push_str("</m:den></m:f>");
    }
    let mut tree = String::new();
    let mut remaining = MATH_WORK;
    emit(&mut tree, 30, 2, &mut remaining, true);
    assert_eq!(remaining, 0);
    let source = group(&tree, true);
    let e = node::tree(&source).unwrap();
    let mut sheet = Sheet::new(&Package::default(), None, &|_, _, _| None);
    let mut composer = Composer {
        sheet: &mut sheet,
        left: MATH_WORK,
        chars: MAX_CHARS,
        glyphs: MAX_GLYPHS,
        upright: false,
        normal: Format::default(),
        base: Format {
            size: EM,
            ..Default::default()
        },
        axis_ratio: 0.25,
        x_height_ratio: 0.45,
    };
    let b = composer.run(&e, Style::new(true), 0);
    assert_eq!(
        composer.left, 0,
        "truncated source must exhaust the layout budget"
    );
    let notes = document(&body(&source), "").map(|(m, _)| !m.warnings.is_empty());
    t.eq(
        10286,
        (
            b.width >= 0. && b.height() >= 0. && b.above <= b.height(),
            notes,
        ),
        (true, Ok(true)),
    );
}
fn bounds(t: &mut Checks) {
    nested(t);
    binary(t);
    let matrix = |count| {
        inline(&format!(
            "<m:m><m:mPr><m:mcs><m:mc><m:mcPr><m:count m:val='1000000000'/><m:mcJc m:val='left'/></m:mcPr></m:mc></m:mcs></m:mPr><m:mr>{}</m:mr></m:m>",
            "<m:e><m:r><m:t>1</m:t></m:r></m:e>".repeat(count)
        ))
    };
    // The layout does not expose the alignment vector. Add a full row
    // to observe how many declared columns can actually be used.
    t.eq(
        10287,
        (matrix(1).text(), matrix(65).ink.len()),
        ("1".into(), 64),
    );
    let empty = measured("");
    t.eq(
        10288,
        (empty.width, empty.height(), empty.above, empty.body.len()),
        (0., 0., 0., 0),
    );
    const RUN: usize = 4096;
    const CHARS: usize = 16384;
    const GLYPHS: usize = 16384;
    let capped = |e: &str, warn: &str| {
        parsed(e).map(|(q, notes)| (q.ink.len(), notes.iter().any(|s| s == warn), q.valid()))
    };
    let run_cap = "math run text capped";
    let char_cap = "equation text capped";
    let glyph_cap = "equation glyph budget reached";
    let large = run_text(&"x".repeat(RUN * 2 + 100));
    let chunks = format!(
        "<m:r>{}</m:r>",
        format!("<m:t>{}</m:t>", "y".repeat(100)).repeat(RUN / 100 + 5)
    );
    t.eq(
        10289,
        [large, chunks].map(|s| capped(&group(&s, false), run_cap)),
        [Ok((RUN, true, true)); 2],
    );
    let many = run_text("abcdefgh").repeat(CHARS / 8 + 100);
    t.eq(
        10290,
        capped(&group(&many, false), char_cap),
        Ok((CHARS, true, true)),
    );
    let rows = group(&run_text(&"z".repeat(500)), false).repeat(CHARS / 500 + 2);
    t.eq(
        10291,
        capped(&format!("<m:oMathPara>{rows}</m:oMathPara>"), char_cap),
        Ok((CHARS, true, true)),
    );
    let w = format!("<w:r><w:t>{}</w:t></w:r>", "a".repeat(RUN + 500));
    t.eq(
        10292,
        capped(&group(&w, false), run_cap),
        Ok((RUN, true, true)),
    );
    let exact = group(&run_text(&"x".repeat(RUN)), false);
    t.eq(
        10293,
        parsed(&exact).map(|(q, notes)| (q.ink.len(), notes.is_empty())),
        Ok((RUN, true)),
    );
    let big = "x".repeat(RUN + 5000);
    let direct = ["", "<m:nor/>", "<m:lit/>"].map(|kind| {
        let r = format!("<m:r><m:rPr>{kind}</m:rPr><m:t>{big}</m:t></m:r>");
        let obj = inline(&r);
        (
            obj.ink.len(),
            obj.valid(),
            capped(&group(&r, false), run_cap),
        )
    });
    t.eq(10294, direct, [(RUN, true, Ok((RUN, true, true))); 3]);
    let ops=format!("<m:nary><m:naryPr><m:chr m:val='∑'/><m:limLoc m:val='subSup'/><m:subHide/><m:supHide/></m:naryPr><m:e>{}</m:e></m:nary>",run_text("abcdefgh")).repeat(GLYPHS/9+100);
    let delims = format!(
        "<m:d><m:dPr><m:begChr m:val='('/><m:sepChr m:val=','/><m:endChr m:val=')'/><m:grow m:val='0'/></m:dPr>{}</m:d>",
        "<m:e/>".repeat(1000)
    );
    let d = parsed(&group(&delims, false))
        .map(|(q, notes)| q.finite && notes.iter().any(|s| s == "delimiter elements capped"));
    t.eq(
        10295,
        ([many, ops].map(|s| capped(&group(&s, false), glyph_cap)), d),
        ([Ok((GLYPHS, true, true)); 2], Ok(true)),
    );
}
fn model(t: &mut Checks) {
    let runs = r#"<m:r><m:t>2x</m:t></m:r><m:r><m:rPr><m:sty m:val="b"/></m:rPr><m:t>A</m:t></m:r><m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:rFonts w:ascii="Liberation Serif"/></w:rPr><m:t>where</m:t></m:r>"#;
    let (_, names) = document(&body(&group(runs, true)), "").unwrap();
    let need = |name: &str, bold, italic| {
        names
            .iter()
            .any(|(f, b, i)| f.eq_ignore_ascii_case(name) && *b == bold && *i == italic)
    };
    t.eq(
        10296,
        [
            need("cambria math", false, false),
            need("cambria math", false, true),
            need("cambria math", true, false),
            need("liberation serif", false, false),
        ],
        [true; 4],
    );
    let constructs = [
        "<m:d><m:dPr><m:shp m:val='match'/></m:dPr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:d>",
        "<m:m><m:mPr><m:mcs><m:mc><m:mcPr><m:mcJc m:val='left'/></m:mcPr></m:mc><m:mc><m:mcPr><m:mcJc m:val='right'/></m:mcPr></m:mc></m:mcs><m:rSpRule m:val='3'/><m:rSp m:val='80'/><m:cGpRule m:val='3'/><m:cGp m:val='160'/></m:mPr><m:mr><m:e><m:r><m:t>1</m:t></m:r></m:e><m:e><m:r><m:t>2</m:t></m:r></m:e></m:mr></m:m>",
        "<m:groupChr><m:groupChrPr><m:chr m:val='⏞'/><m:pos m:val='top'/><m:vertJc m:val='top'/></m:groupChrPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:groupChr>",
        "<m:phant><m:phantPr><m:show m:val='0'/><m:zeroWid/><m:zeroAsc/><m:zeroDesc/></m:phantPr><m:e><m:r><m:t>p</m:t></m:r></m:e></m:phant>",
    ];
    let args = constructs.map(|x| {
        let e = node::tree(x).unwrap();
        let mut n = 0;
        e.visit(&mut |node| {
            n += usize::from(node.name == "e");
            true
        });
        n
    });
    let (m, _) = document(&body(&group(&constructs.concat(), true)), "").unwrap();
    let q = Equation::from(model_objects(&m)[0]);
    t.eq(
        10297,
        (
            args,
            q.valid(),
            q.text().contains("12"),
            q.glyph('x').is_some(),
            q.glyph('p').is_none(),
        ),
        ([2, 2, 1, 1], true, true, true, true),
    );
}
