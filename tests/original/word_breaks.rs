//! Inspect candidate boundaries before width fitting. Running the
//! formatter at a narrow width instead would conflate candidates with
//! forced progress through unbreakable words.
use super::{Arc, Checks, empty, lines, model::*};
use lines::{Boundary, PageNumber, boundary, units};

#[derive(Clone, Copy, Debug, PartialEq)]
enum BreakAt {
    No,
    Yes,
    End,
}
use BreakAt::*;

fn paragraph(text: &str) -> Paragraph {
    let font = Arc::new(empty());
    let mut p = Paragraph {
        style: Default::default(),
        mark: font.clone(),
        runs: vec![],
        line: 0,
    };
    for (i, part) in text.split('\u{fffc}').enumerate() {
        if i != 0 {
            let o = Object {
                graphic: Graphic::Placeholder,
                boxes: vec![],
                float: None,
                w: 10.,
                h: 10.,
                descent: 0.,
                rotate: 0.,
            };
            p.runs.push(Run {
                font: font.clone(),
                content: Inline::Object(Arc::new(o)),
            });
        }
        if !part.is_empty() {
            p.runs.push(Run {
                font: font.clone(),
                content: Inline::Text(part.into()),
            })
        }
    }
    p
}
fn breaks(text: &str) -> Vec<BreakAt> {
    candidates(&paragraph(text))
}
fn decision(edge: Boundary) -> BreakAt {
    match edge {
        Boundary::None => No,
        Boundary::Allowed => Yes,
        Boundary::Required(_) => End,
    }
}
pub(super) fn length(s: &str) -> usize {
    breaks(s).len() - 1
}
pub(super) fn cuts(s: &str) -> Vec<usize> {
    let b = breaks(s);
    (1..b.len() - 1).filter(|&i| b[i] != No).collect()
}
fn candidates(p: &Paragraph) -> Vec<BreakAt> {
    let mut fuel = 1 << 20;
    let atoms = units(
        p,
        PageNumber {
            value: 1,
            format: "decimal",
        },
        &mut fuel,
    )
    .unwrap();
    (0..=atoms.len())
        .map(|i| decision(boundary(&atoms, i)))
        .collect()
}
fn at(text: &str, i: isize) -> BreakAt {
    let p = paragraph(text);
    let atoms = units(
        &p,
        PageNumber {
            value: 1,
            format: "decimal",
        },
        &mut (1 << 20),
    )
    .unwrap();
    decision(boundary(&atoms, i as usize))
}
fn offsets(list: &[BreakAt], want: BreakAt) -> Vec<usize> {
    (1..list.len() - 1).filter(|&i| list[i] == want).collect()
}
fn allowed(s: &str) -> Vec<usize> {
    offsets(&breaks(s), Yes)
}
pub(super) fn suffix(s: &str) -> bool {
    let whole = breaks(s);
    s.char_indices()
        .enumerate()
        .skip(1)
        .all(|(k, (i, _))| whole[k] == No || breaks(&s[i..])[1..] == whole[k + 1..])
}
fn custom(xml: &str, text: &str) -> Vec<BreakAt> {
    let s = super::document(&format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"));
    let settings = format!("<w:settings>{xml}</w:settings>");
    let parts = super::archive(&[("word/document.xml", &s), ("word/settings.xml", &settings)]);
    let pkg = super::Package::read(std::io::Cursor::new(parts), &|| false).unwrap();
    let (m, _) = super::resolve(&pkg);
    let Block::Para(p) = &m.blocks[0] else {
        unreachable!()
    };
    candidates(p)
}
fn configured(xml: &str, text: &str) -> Vec<usize> {
    offsets(&custom(xml, text), Yes)
}
pub(super) fn suffix_disabled(text: &str) -> bool {
    let full = custom(DISABLED, text);
    full.len() == text.chars().count() + 1
        && text
            .char_indices()
            .enumerate()
            .skip(1)
            .all(|(k, (i, _))| full[k] == No || custom(DISABLED, &text[i..])[1..] == full[k + 1..])
}
const DISABLED: &str = "<w:compat><w:doNotUseEastAsianBreakRules/></w:compat>";
const CUSTOM: &str = "<w:noLineBreaksBefore w:val='文'/><w:noLineBreaksAfter w:val='中'/>";
pub(super) fn run(t: &mut Checks) {
    let ab = breaks("ab");
    let empty = breaks("");
    t.ok(8239, ab == [No, No, End] && empty == [End]);
    t.eq(8240, breaks("ab  cd"), [No, No, No, No, Yes, No, End]);
    t.ok(
        8241,
        breaks("a\u{a0}b") == [No, No, No, End]
            && breaks("a\u{2011}b") == [No, No, No, End]
            && breaks("e\u{301} x") == [No, No, No, Yes, End],
    );
    t.eq(
        8242,
        ["a-b", "a\u{fffc}b", "a\u{2028}b"].map(breaks),
        [[No, No, Yes, End], [No, Yes, Yes, End], [No, No, End, End]],
    );
    t.ok(
        8243,
        breaks("wo.x x") == [No, No, No, No, No, Yes, End] && breaks("(x)") == [No, No, No, End],
    );
    let line = "one two中文 three-four。 five";
    t.ok(8244, !allowed(line).is_empty() && suffix(line));
    t.eq(8245, breaks("中文。「中"), [No, Yes, No, Yes, No, End]);
    t.eq(8246, [at("abc", -1), at("abc", 9)], [No, No]);
    t.ok(
        8247,
        configured(DISABLED, "文。") == [1]
            && configured("<w:noLineBreaksBefore w:val='文'/>", "中文").is_empty()
            && configured("", "中文") == allowed("中文"),
    );
    t.ok(8296, empty == [End] && at("", -1) == No && at("", 1) == No);
    t.eq(
        8297,
        ["hello world", "a  b", "word "].map(allowed),
        [vec![6], vec![3], vec![]],
    );
    t.eq(
        8298,
        [
            "a\nb",
            "a\rb",
            "a\r\nb",
            "a\u{2028}b\u{2029}c",
            "a\u{b}b\u{c}c\u{85}d",
        ]
        .map(|s| offsets(&breaks(s), End)),
        [vec![2], vec![2], vec![3], vec![2, 4], vec![2, 4, 6]],
    );
    t.eq(
        8299,
        ["foo-bar", "-5", "1-2", "a--b"].map(allowed),
        [vec![4], vec![], vec![], vec![3]],
    );
    t.eq(
        8300,
        ["co\u{ad}op", "a\u{ad}5"].map(allowed),
        [vec![3], vec![2]],
    );
    t.eq(
        8301,
        ["foo/bar", "1/2", "2026/11/28"].map(allowed),
        [vec![4], vec![], vec![]],
    );
    t.ok(
        8302,
        ["$1,234.56", "100%", "(100)%", "€99.95", "20°C"]
            .iter()
            .all(|s| allowed(s).is_empty()),
    );
    t.eq(
        8303,
        ["a ) b", "( a ) b", "hello, world!", "wait…now"].map(allowed),
        [vec![4], vec![6], vec![7], vec![]],
    );
    t.ok(
        8304,
        ['\u{a0}', '\u{2011}', '\u{2060}', '\u{202f}', '\u{feff}']
            .iter()
            .all(|ch| {
                [
                    format!("a{ch}b"),
                    format!("a {ch}b"),
                    format!("a{ch}\u{301}b"),
                ]
                .iter()
                .all(|s| allowed(s).is_empty())
            }),
    );
    t.eq(8305, allowed("foo\u{200b}bar"), [4]);
    t.eq(
        8306,
        ["a—b", "a——b", "(—a—)", "a–b"].map(allowed),
        [vec![1, 2], vec![1, 3], vec![2, 3], vec![2]],
    );
    t.eq(
        8307,
        [
            breaks("a \u{301}b")[2],
            breaks("中\u{301}文")[1],
            breaks("中\u{200d}文")[1],
        ],
        [No; 3],
    );
    t.eq(
        8308,
        ["a\u{fffc}b", "axb"].map(allowed),
        [vec![1, 2], vec![]],
    );
    t.eq(8309, allowed("中文漢字"), [1, 2, 3]);
    t.eq(
        8310,
        ["文。", "「文」", "あった"].map(allowed),
        [vec![], vec![], vec![2]],
    );
    t.eq(
        8311,
        [
            configured(DISABLED, "文。"),
            configured(DISABLED, "「文"),
            configured(CUSTOM, "中文漢"),
        ],
        [vec![1], vec![1], vec![2]],
    );
    t.ok(
        8312,
        [
            "foo - bar",
            "$1,234.56 per unit",
            "「日本語。」次の文",
            "(a) b  c",
            "a\r\nb\u{2028}c",
            "foo/bar 1/2 a—b",
        ]
        .into_iter()
        .all(suffix)
            && breaks("hi").len() == 3,
    );
}
