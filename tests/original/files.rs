use super::{Checks, Scratch};
use crate::{
    buffer::{Buffer, Pos},
    document::{Document, Eol, Format},
    editor::Editor,
    file,
    input::{Key, Mods, Nav},
    pager::Pager,
};
use std::{fmt::Write, fs};

pub(super) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    t.ok(300, file::decode(b"hello world\nplain text").is_ok());
    t.ok(301, file::decode(b"\x7fELF\0\x01\x02").is_err());
    save_matrix(t, &tmp);
    pager(t, &tmp);
}

fn save_matrix(t: &mut Checks, tmp: &Scratch) {
    use Eol::*;
    let long = "x".repeat(5000);
    for (i, (eol, bom, final_newline, text)) in [
        (Lf, false, true, "alpha\nbeta"),
        (Lf, false, false, "alpha\nbeta"),
        (CrLf, false, true, "alpha\r\nbeta"),
        (CrLf, false, false, "alpha\r\nbeta"),
        (Cr, false, true, "alpha\rbeta"),
        (Lf, true, true, "alpha\nbeta"),
        (CrLf, true, true, "alpha\r\nbeta"),
        (Lf, false, true, ""),
        (Lf, false, false, "only"),
        (Lf, false, true, "a\n"),
        (Lf, false, true, "\n\nx\n"),
        (Lf, false, true, "测试 😀\ncafé"),
        (Lf, false, true, "a\rb"),
        (Lf, false, true, long.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        let id = 1481 + 6 * i;
        let path = tmp.0.join(format!("save-{i}.txt"));
        // Spec.hs uses fromText, which separates one terminating newline
        // from the body. The case supplies its own final-newline flag.
        let d = Document::new(
            Buffer::from_file(text).0,
            Format {
                eol,
                bom,
                final_newline,
            },
        );
        let stamp = file::save(&d, &path, None).unwrap();
        let raw = fs::read(&path).unwrap();
        t.eq(id, stamp.len, raw.len() as u64);
        t.eq(id + 1, raw.starts_with(b"\xef\xbb\xbf"), bom);
        let loaded = file::open(&path, false).unwrap();
        t.eq(id + 2, loaded.format.bom, bom);
        t.eq(id + 3, loaded.format.final_newline, final_newline);
        t.eq(id + 4, loaded.buffer.text(), d.buffer.text());
        let saved = file::save(&loaded, &path, loaded.stamp).is_ok();
        t.ok(id + 5, saved && fs::read(&path).unwrap() == raw);
    }
}

// The two numbered fixtures ending in LF differ from inserting a blank
// line in the editor. Pin both encodings independently of the round-trip.
#[test]
fn terminating_newline_and_trailing_empty_line() {
    for (source, with_blank) in [("a\n", "a\n\n"), ("\n\nx\n", "\n\nx\n\n")] {
        for (buffer, expected) in [
            (Buffer::from_file(source).0, source),
            (Buffer::new(source), with_blank),
        ] {
            let mut encoded = Vec::new();
            file::encode(&Document::new(buffer, Format::default()), &mut encoded).unwrap();
            assert_eq!(encoded, expected.as_bytes());
        }
    }
}

fn pager(t: &mut Checks, tmp: &Scratch) {
    let p = tmp.file("read.log", "first\nsecond\nthird");
    let mut d = Pager::open(&p).unwrap();
    let window = d.pager.as_mut().unwrap();
    window.fill(&p, 0, 3).unwrap();
    t.eq(2968, window.selected(Pos::start(5), Pos::ZERO), None);
    let mut view = Editor::new(24, 80, Default::default());
    view.loaded(d);
    view.update(Key::Nav(
        Nav::Down,
        Mods {
            shift: true,
            ..Default::default()
        },
    ));
    view.update(Key::Ctrl('c'));
    t.eq(2967, view.clipboard.as_str(), "first\nsecond");
    view.update(Key::Esc);
    t.eq(2969, view.doc().anchor, None);

    for (i, text) in [
        "a\nb\nc\n",
        "a\nb\nc",
        "a\r\nb\r\nc\r\n",
        "a\rb\rc\r",
        "\n\n\nx\n\n",
        "only one line",
        "",
        // The Haskell fixture encodes three decimal characters as UTF-8.
        "\u{ef}\u{bb}\u{bf}a\nb\n",
        "测试\n😀 emoji\ncafé\n",
        "a\n\n",
    ]
    .into_iter()
    .enumerate()
    {
        let path = tmp.file("view.log", text);
        let mut p = Pager::open(&path).unwrap().pager.unwrap();
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let expected = normalized
            .strip_suffix('\n')
            .unwrap_or(&normalized)
            .split('\n')
            .collect::<Vec<_>>();
        t.eq(731 + 2 * i, p.total, expected.len());
        p.fill(&path, 0, p.total).unwrap();
        t.eq(732 + 2 * i, p.lines, expected);
    }

    let lines = |n| {
        let mut s = String::new();
        for i in 1..=n {
            writeln!(s, "line {i}").unwrap()
        }
        s
    };
    let path = tmp.file("view.log", lines(3007));
    let mut doc = Pager::open(&path).unwrap();
    let p = doc.pager.as_mut().unwrap();
    t.eq(751, p.total, 3007);
    t.ok(763, !p.contains(0, 10));
    p.fill(&path, 0, 2030).unwrap();
    t.ok(764, p.contains(0, 10));
    t.ok(765, !p.contains(2997, 10));
    for (i, row) in [0, 1, 999, 1000, 1001, 2000, 3006].into_iter().enumerate() {
        p.fill(&path, row, 1).unwrap();
        t.eq(
            i + 752,
            p.get(row),
            Some(format!("line {}", row + 1).as_str()),
        );
    }
    p.fill(&path, 998, 4).unwrap();
    t.eq(
        759,
        (998..1002).filter_map(|i| p.get(i)).collect::<Vec<_>>(),
        ["line 999", "line 1000", "line 1001", "line 1002"],
    );
    let mut e = Editor::new(14, 80, Default::default());
    e.loaded(doc);
    e.update(Key::Nav(Nav::PageUp, Mods::default()));
    t.eq(762, e.doc().cursor.line, 0);
    e.update(Key::Nav(
        Nav::End,
        Mods {
            ctrl: true,
            ..Default::default()
        },
    ));
    t.eq(760, e.doc().cursor.line, 3006);
    let top = e.doc().top.line;
    t.ok(761, (top..top + e.layout().view.height).contains(&3006));

    let path = tmp.file("long.log", "x".repeat(400000));
    let mut p = Pager::open(&path).unwrap().pager.unwrap();
    t.eq(766, p.total, 1);
    p.fill(&path, 0, 1).unwrap();
    t.eq(767, p.lines.len(), 1);
    t.ok(768, p.get(0).is_some_and(|l| l.len() <= 65536));
    let path = tmp.file("long.log", "x".repeat(300000) + "\n" + &lines(3000));
    let mut p = Pager::open(&path).unwrap().pager.unwrap();
    p.fill(&path, 2000, 2).unwrap();
    t.eq(
        769,
        (p.get(2000), p.get(2001)),
        (Some("line 2000"), Some("line 2001")),
    );
    let path = tmp.file(
        "long.log",
        String::from("downloading 10%\rdownloading 100%\n")
            + &(1..=50).map(|i| format!("l{i}\n")).collect::<String>(),
    );
    t.eq(770, Pager::open(&path).unwrap().pager.unwrap().total, 51);
}
