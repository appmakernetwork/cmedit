//! The four paragraphs, Unicode fallbacks, projection and drag checks
//! from Spec.hs. The source cursor stays separate from the reading caret.
use super::{Editor, Effect, mouse::Drag};
use crate::{
    buffer::Pos,
    formats::{Emphasis, rtf},
    input::{Button, Key, Mods, Mouse, Nav},
    original::{
        Checks, Scratch,
        editor::{editor, keys, screen},
    },
    width,
};
const RTF: &str = r"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\froman Times;}}{\colortbl;\red0\green0\blue0;\red200\green0\blue0;}{\*\generator Riched20;}{\info{\title Secret}}\pard\qc\b Heading\b0\par
\pard\ql Plain \i slanted\i0  and \cf2 red\cf0  and \ul under\ulnone .\par
\pard\v hidden\v0 shown\par
\pard Caf\'e9 \u233?X \ldblquote q\rdblquote \emdash end\par
}";
fn runs(t: &mut Checks) {
    t.ok(771, rtf::looks_like(RTF.as_bytes()));
    t.ok(772, !rtf::looks_like(b"hello"));
    let mut d = rtf::read(RTF).unwrap();
    let text = d.body.text();
    for (i, s) in [
        "fonttbl", "Times", "colortbl", "Riched20", "Secret", "\\par", "\\pard",
    ]
    .iter()
    .enumerate()
    {
        t.ok(773 + i, !text.contains(s));
    }
    let f = d.formatted.as_mut().unwrap();
    t.eq(780, f.count, 4);
    t.eq(781, d.body.line(0).as_ref(), "Heading");
    t.eq(783, d.body.line(2).as_ref(), "shown");
    t.eq(784, d.body.line(3).as_ref(), "Café éX “q”—end");
    let style = |s: &str| {
        let x = text[..text.find(s).unwrap()].chars().count();
        (x..x + s.chars().count())
            .map(|n| {
                d.spans
                    .iter()
                    .find(|r| (r.start..r.end).contains(&n))
                    .map(|r| (r.style, r.color))
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
    };
    t.ok(785, style("slanted").iter().all(|r| r.0.italic));
    t.ok(786, style("under").iter().all(|r| r.0.underline));
    t.ok(787, style("red").iter().all(|r| r.1 == Some([200, 0, 0])));
    t.ok(
        788,
        style("Plain ")
            .iter()
            .all(|r| *r == (Emphasis::default(), None)),
    );
    t.ok(789, style(&d.body.line(1)).iter().all(|r| !r.0.bold));
    let mut counts = vec![];
    let compact = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    for (i, w) in [20, 40, 80].into_iter().enumerate() {
        let b = f.fit(&d.body, w, 8);
        let mut fit = true;
        let mut in_range = true;
        counts.push(b.lines());
        for j in 0..b.lines() {
            let l = f.line(j).unwrap();
            let s = b.line(j);
            let start = l.start as usize;
            fit &= l.pad as usize + width::cells(&s) <= w;
            in_range &= start + s.chars().count() <= d.body.stream_len()
                && d.spans
                    .iter()
                    .all(|r| r.start <= r.end && r.end <= d.body.stream_len());
        }
        t.ok(790 + i * 3, fit);
        t.ok(791 + i * 3, in_range);
        t.eq(792 + i * 3, compact(&b.text()), compact(&text));
        if w == 40 {
            t.eq(800, f.line(0).unwrap().pad, 16)
        }
        if w == 80 {
            t.eq(782, f.line(0).unwrap().pad, 36)
        }
    }
    t.ok(799, counts[0] >= counts[2]);
    let uc = |n, s: &str| {
        rtf::read(&format!(r"{{\rtf1\uc{n} {s}}}"))
            .unwrap()
            .body
            .text()
            .into_owned()
    };
    for (i, (n, s, expected)) in [
        (1, r"[\u233?]", "[é]"),
        (2, r"[\u233??]", "[é]"),
        (0, r"[\u233]x", "[é]x"),
        (1, r"[\u233\'e9]", "[é]"),
        (1, r"[\u9731\loch ]", "[☃]"),
        (2, r"[\u233{}]", "[é]"),
        (0, r"[\u-1]", "[\u{ffff}]"),
        (0, r"[\u55357]", "[�]"),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(801 + i, uc(n, s), expected);
    }
    t.eq(809, uc(0, r"[\u111411200000000]").chars().count(), 3);
    for (i, s) in [
        r"{\rtf1",
        r"{\rtf1\b",
        "}}}}",
        r"{\rtf1 \u",
        r"{\rtf1 \'z",
        r"{\rtf1 \'",
        r"{\rtf1 {\*\unknown",
        r"{\rtf1 \uc99 \u65?x",
    ]
    .iter()
    .enumerate()
    {
        t.ok(810 + i, std::panic::catch_unwind(|| rtf::read(s)).is_ok());
    }
}
fn view(t: &mut Checks) {
    let tmp = Scratch::new();
    let path = tmp.file("doc.rtf", RTF);
    let mut e = editor("");
    crate::app::load(&mut e, &path);
    let same = |e: &Editor| e.doc().source_document().buffer.text() == RTF;
    t.ok(818, e.doc().is_rtf_preview());
    t.ok(819, same(&e));
    e.update(Key::Alt('t'));
    t.ok(820, !e.doc().is_rtf_preview());
    t.ok(834, screen(&e).cursor.is_some());
    e.update(Key::Alt('t'));
    t.ok(821, e.doc().is_rtf_preview());
    t.ok(822, same(&e));
    e.update(Key::Char('X'));
    t.ok(823, same(&e));
    t.ok(824, !e.doc().modified());
    t.ok(833, screen(&e).cursor.is_none());
    let v = e.layout().view;
    t.ok(
        831,
        e.doc()
            .reader
            .as_ref()
            .and_then(|r| r.view().formatted.as_ref())
            .is_some_and(|f| f.current(v.width, v.tab)),
    );
    let mut short = v;
    short.height = 5;
    e.doc_mut().scroll(-99, short);
    t.eq(844, e.doc().top.line, 0);
    e.doc_mut().scroll(999, short);
    t.ok(
        845,
        e.doc().top.line <= e.doc().buffer.lines().saturating_sub(5),
    );
    keys(&mut e, [Key::Alt('t'), Key::Char('X')]);
    t.ok(825, e.doc().modified());
    keys(
        &mut e,
        [
            Key::Ctrl('a'),
            Key::Paste(r"{\rtf1 One\par Two\par}".into()),
            Key::Alt('t'),
        ],
    );
    t.eq(
        830,
        e.doc()
            .reader
            .as_ref()
            .and_then(|r| r.view().formatted.as_ref())
            .map(|f| f.count),
        Some(2),
    );
    let mut txt = editor("");
    crate::app::load(&mut txt, &tmp.file("notes.txt", "hello"));
    t.ok(826, !txt.doc().is_rtf_preview());
    txt.update(Key::Alt('t'));
    t.ok(827, !txt.doc().is_rtf_preview());
    let mut e = editor("");
    let mut jobs = crate::app::Jobs::default();
    crate::app::apply(
        &mut e,
        vec![Effect::Jump(path.clone(), Pos::start(1), 3)],
        &mut jobs,
    );
    t.ok(
        828,
        e.doc().path.as_ref() == Some(&path) && !e.doc().is_rtf_preview(),
    );
    let mut e = editor("");
    crate::app::apply(
        &mut e,
        vec![
            Effect::Jump(tmp.file("other.txt", "hello"), Pos::start(1), 3),
            Effect::Open(path),
        ],
        &mut jobs,
    );
    t.ok(829, e.doc().is_rtf_preview());
}
fn scroll(t: &mut Checks) {
    let tmp = Scratch::new();
    let mut e = editor("");
    let many = format!(
        "{{\\rtf1\\ansi{}}}",
        (1..=400)
            .map(|i| format!("\\pard Paragraph number {i}.\\par\n"))
            .collect::<String>()
    );
    crate::app::load(&mut e, &tmp.file("bar.rtf", many));
    let b = e.vertical_bar(e.layout()).unwrap();
    let click = |e: &mut Editor, x, y, pressed, drag| {
        e.update(Key::Mouse(Mouse {
            x,
            y,
            pressed,
            drag,
            button: Button::Left,
            mods: Mods::default(),
            clicks: 1,
        }));
    };
    let old = e.doc().source_document().cursor;
    t.eq(835, b.total, e.doc().buffer.lines());
    click(&mut e, b.rect.x, b.rect.y + 2 * b.rect.h / 3, true, false);
    let mid = e.doc().top.line;
    t.ok(836, mid > b.total / 3);
    t.eq(839, e.doc().source_document().cursor, old);
    click(&mut e, b.rect.x, b.rect.y + b.rect.h - 1, true, true);
    let bottom = e.doc().top.line;
    t.ok(837, bottom > mid);
    click(&mut e, b.rect.x, b.rect.y, true, true);
    t.ok(838, e.doc().top.line < bottom);
    click(&mut e, b.rect.x, b.rect.y, false, false);
    let top = e.doc().top.line;
    click(&mut e, 5, 5, true, false);
    t.ok(840, matches!(e.drag, Drag::Text(_)));
    t.eq(841, e.doc().source_document().cursor, old);
    t.eq(842, e.doc().top.line, top);
    click(&mut e, 5, 5, false, false);
    t.ok(843, !matches!(e.drag, Drag::Text(_)));
    let body=(1..=2000).map(|i|format!("\\pard\\ql Paragraph {i} with \\b some bold\\b0  and \\i italic\\i0 text in it to wrap.\\par\n")).collect::<String>();
    let big = format!("{{\\rtf1\\ansi{{\\colortbl;\\red0\\green0\\blue0;}}{body}}}");
    let mut e = Editor::new(30, 100, Default::default());
    crate::app::load(&mut e, &tmp.file("big.rtf", &big));
    assert!(e.doc().is_rtf_preview());
    let start = std::time::Instant::now();
    std::hint::black_box(rtf::read(&big).unwrap());
    let bound = start.elapsed().max(std::time::Duration::from_millis(50));
    let start = std::time::Instant::now();
    for _ in 0..100 {
        e.update(Key::Nav(Nav::Down, Mods::default()));
    }
    std::hint::black_box(e.doc().top);
    t.ok(832, start.elapsed() < bound);
}
pub(crate) fn run(t: &mut Checks) {
    runs(t);
    view(t);
    scroll(t);
}
