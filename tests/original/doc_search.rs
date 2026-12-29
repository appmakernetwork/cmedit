//! Spec.hs workspace document extraction, exclusion from replacement,
//! and landing on a specific logical address in a formatted reader.
use crate::{
    buffer::{Buffer, Pos},
    csv::Cell,
    document::Document,
    editor::{Editor, Effect},
    formats::{Kind, Reader, Section},
    input::Key,
    menu::Action,
    original::{
        Checks, Scratch,
        editor::{editor, keys},
    },
    search_panel::{
        Hit, Query, ResultFile, Version,
        documents::{self, Destination, Unit},
    },
    workspace::binary_extension,
};
use std::path::Path;
fn hits(kind: Kind, text: &[&str], term: &str) -> Vec<(usize, String)> {
    let parts = text.iter().map(|s| Buffer::new(s)).collect::<Vec<_>>();
    let matcher = Query {
        term: term.into(),
        ..Default::default()
    }
    .compile()
    .unwrap();
    let mut out = vec![];
    documents::visit(
        kind,
        &parts,
        || false,
        |unit, row, line| {
            if !matcher.matches(line, 100).is_empty() {
                let index = if kind == Kind::Docx { row } else { unit.part };
                out.push((index + 1, unit.label(kind, row)));
            }
            true
        },
    )
    .unwrap();
    out
}
fn extract(t: &mut Checks) {
    let b = hits(
        Kind::Epub,
        &[
            "Chapter one text\nalpha here",
            "Chapter two text\nalpha again",
        ],
        "alpha",
    );
    t.eq(3848, b.len(), 2);
    t.eq(3849, b.first().map(|v| v.0), Some(1));
    t.eq(3850, b.first().map(|v| v.1.as_str()), Some("ch.1"));
    t.eq(3851, b.get(1).map(|v| v.0), Some(2));
    let d = hits(
        Kind::Docx,
        &["Chapter one text\nalpha here\nChapter two text\nalpha again"],
        "alpha",
    );
    t.eq(3852, d.first().map(|v| v.0), Some(2));
    t.eq(3853, d.get(1).map(|v| v.0), Some(4));
    t.eq(3854, d.first().map(|v| v.1.as_str()), Some("¶2"));
    let sheets = ["x,find me\n,y", "find me too"];
    let w = hits(Kind::Xlsx, &sheets, "find me");
    t.eq(3855, w.len(), 2);
    for (i, s) in ["B1", "A1"].into_iter().enumerate() {
        t.eq(3856 + 2 * i, w.get(i).map(|v| v.0), Some(i + 1));
        t.eq(3857 + 2 * i, w.get(i).map(|v| v.1.as_str()), Some(s));
    }
    t.eq(
        3860,
        hits(
            Kind::Xlsx,
            &["name,note\nalice,\"line one\nline two\"\nbob,needle"],
            "needle",
        ),
        [(1, "B3".to_string())],
    );
    t.eq(3861, hits(Kind::Xlsx, &sheets, "x find").len(), 0);
    for (i, (row, col, label)) in [
        (0, 0, "A1"),
        (0, 25, "Z1"),
        (0, 26, "AA1"),
        (11, 27, "AB12"),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(3862 + i, Cell::new(row, col).name(), label);
    }
    for (i, (path, want)) in [
        ("paper.pdf", true),
        ("/a/b/Report.DOCX", true),
        ("Main.hs", false),
        ("x.zip", false),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(3867 + i, documents::extension(Path::new(path)), want);
    }
    t.ok(
        3871,
        ["a.pdf", "a.docx", "a.xlsx", "a.epub", "a.ods", "a.odt"]
            .iter()
            .all(|p| binary_extension(Path::new(p))),
    );
    t.ok(3872, !binary_extension(Path::new("a.rtf")));
}
fn exclusion(t: &mut Checks) {
    let row = |path: &str, version| {
        let mut r = ResultFile::new(path.into(), version);
        r.count = 1;
        r.hits.push(Hit {
            pos: Pos::start(0),
            len: 3,
            count: 1,
            snippet: "foo".into(),
            unit: None,
            offset: 0,
        });
        r
    };
    let mut e = editor("");
    e.root = "/p".into();
    e.update(Key::CtrlShift('h'));
    let p = &mut e.panel;
    p.fields[0].text = "foo".into();
    p.docs = true;
    p.snapshot = Some(p.query(&e.root));
    p.add(row("/p/a.pdf", Version::Document(Kind::Pdf, None)));
    p.add(row("/p/b.txt", Version::Open(1, 0)));
    let a = Path::new("/p/a.pdf");
    let b = Path::new("/p/b.txt");
    t.eq(
        3873,
        p.files.iter().map(|f| f.path.as_path()).collect::<Vec<_>>(),
        [a, b],
    );
    t.eq(
        3874,
        p.replaceable_files(None)
            .map(|f| f.path.as_path())
            .collect::<Vec<_>>(),
        [b],
    );
    t.eq(3875, p.skipped_documents(), 1);
    t.ok(3876, !p.files[0].replaceable());
    t.ok(3877, p.files[1].replaceable());
    p.files.pop();
    p.total = 1;
    p.rebuild();
    t.ok(3878, e.stage(None, false).is_empty());
    t.ok(3879, e.panel.note.contains("cannot write"));
}
fn reader(path: &Path, s: &str) -> Editor {
    let mut e = editor("");
    let mut d = Document::reader(Reader::new(Kind::Docx, vec![Section::text("", s)]));
    d.path = Some(path.into());
    e.loaded(d);
    e
}
fn landing(t: &mut Checks) {
    let tmp = Scratch::new();
    let path = tmp.0.join("f.docx");
    let base = || reader(&path, "alpha beta\ngamma delta\nbeta again");
    let mut e = base();
    let menu = e.menu_items(2);
    let has = |c| menu.iter().any(|it| it.action == Action::Key(Key::Ctrl(c)));
    t.ok(3880, has('f'));
    t.ok(3881, !has('r'));
    e.update(Key::Ctrl('f'));
    keys(&mut e, "beta".chars().map(Key::Char));
    e.update(Key::Enter);
    let first = e.doc().selection();
    t.ok(
        3882,
        first.is_some() && !e.doc().clipboard_text().is_empty(),
    );
    t.eq(3883, e.doc().clipboard_text(), "beta");
    e.update(Key::Function(3, Default::default()));
    t.ok(3884, e.doc().selection() != first);
    let land = |e: &mut Editor, line, col| {
        let hit = Destination {
            kind: Kind::Docx,
            stamp: None,
            unit: Unit {
                part: 0,
                cell: None,
            },
            pos: Pos::new(line, col),
            len: 4,
        };
        crate::app::apply(
            e,
            vec![Effect::DocumentMatch(e.doc().path.clone().unwrap(), hit)],
            &mut Default::default(),
        );
    };
    let mut e = reader(&tmp.0.join("repeat.docx"), "beta and beta");
    land(&mut e, 0, 9);
    t.eq(3885, e.doc().selection().map(|v| v.0.col), Some(9));
    let mut e = base();
    land(&mut e, 2, 0);
    t.ok(3886, e.loading.is_none() && e.doc().selection().is_some());
    t.eq(3887, e.doc().clipboard_text(), "beta");
    t.eq(3888, e.doc().selection().map(|v| v.0.line), Some(2));
}
pub(crate) fn run(t: &mut Checks) {
    extract(t);
    exclusion(t);
    landing(t);
}
