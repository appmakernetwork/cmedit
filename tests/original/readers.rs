//! Spec.hs container guards and layout-coordinate selection. The reference
//! has a separate RtfDoc. Rust's read-only document holds its projected
//! lines in the buffer and keeps the source in Reader.
use super::{Editor, Effect};
use crate::{
    buffer::{Buffer, Pos},
    csv::Cell,
    document::{Document, Viewport},
    formats::{Kind, Reader, Section, rtf},
    input::{Button, Key, Mods, Mouse, Nav},
    menu::Action,
    original::{
        Checks,
        editor::{editor, keys, screen},
    },
    width,
};

fn part(title: &str, text: &str) -> Section {
    // mkPar sets no additional paragraph spacing.
    let src = format!(r"{{\rtf1 {}\par}}", text.replace('\n', r"\par "));
    let mut p = rtf::read(&src).unwrap();
    p.title = title.into();
    p
}
fn read(kind: Kind, path: &str, parts: Vec<Section>) -> Editor {
    let mut r = Reader::new(kind, parts);
    r.listing = Some(Buffer::new("listing"));
    let mut d = Document::reader(r);
    d.path = Some(path.into());
    let mut e = editor("");
    e.loaded(d);
    e.status.clear();
    e
}
fn epub() -> Editor {
    read(
        Kind::Epub,
        "/tmp/x.epub",
        vec![
            part("One", "Chapter one text\nmore"),
            part("Two", "Chapter two text\nand more\nthe end"),
        ],
    )
}
fn docx() -> Editor {
    read(
        Kind::Docx,
        "/tmp/x.docx",
        vec![part(
            "Document",
            "Chapter one text\nmore\nChapter two text\nand more\nthe end",
        )],
    )
}
fn workbook() -> Editor {
    read(
        Kind::Xlsx,
        "/tmp/x.xlsx",
        vec![Section::text("S1", "a"), Section::text("S2", "b")],
    )
}
fn reader(e: &Editor) -> &Reader {
    e.doc().reader.as_ref().unwrap()
}
fn has(e: &Editor, index: usize, a: Action) -> bool {
    e.menu_items(index).iter().any(|i| i.action == a)
}
fn ctrl(c: char) -> Action {
    Action::Key(Key::Ctrl(c))
}
fn archive(e: &Editor) -> bool {
    e.menu_items(3).iter().any(|i| {
        i.action == Action::Archive
            || i.action == Action::Key(Key::Alt('t'))
                && (i.label.contains("Archive") || i.label.contains("Document"))
    })
}
fn containers(t: &mut Checks) {
    let mut book = epub();
    let mut wb = workbook();
    let mut doc = docx();
    t.ok(1128, book.doc().readonly);
    t.ok(1129, book.doc().source_buffer().is_none());
    t.ok(1130, book.doc().reader.is_some());
    t.ok(1131, wb.doc().reader.is_some());
    // The RTF preview has an editable source. A binary container keeps
    // its reader on the source, even before the archive menu is built.
    let container = |e: &Editor| {
        e.doc()
            .source_document()
            .reader
            .as_ref()
            .is_some_and(|r| r.listing.is_some())
    };
    t.ok(1132, container(&book) && container(&wb));
    let mut r = editor(r"{\rtf1 hi}");
    r.doc_mut().path = Some("/tmp/x.rtf".into());
    r.update(Key::Alt('t'));
    t.ok(1133, r.doc().is_rtf_preview() && !container(&r));
    book.doc_mut().revision = 999;
    book.ensure_visible();
    t.ok(
        1134,
        book.doc().laid_out() && book.doc().buffer.line(0) == "Chapter one text",
    );
    for (base, make) in [(1135, epub as fn() -> Editor), (1140, workbook)] {
        for (i, a) in [
            ctrl('s'),
            Action::SaveAll,
            Action::Revert,
            ctrl('v'),
            ctrl('x'),
        ]
        .into_iter()
        .enumerate()
        {
            let mut e = make();
            let effects = e.action(a);
            t.eq(base + i, (effects.len(), !e.status.is_empty()), (0, true));
        }
    }
    // The Rust projection already lives in the buffer. Exercise the
    // synchronization boundary and check for the original empty backing.
    let before = wb.doc().buffer.clone();
    wb.doc_mut().commit_table_edit();
    t.eq(
        1145,
        (
            wb.doc().buffer == before,
            wb.doc().source_buffer().is_none(),
        ),
        (true, true),
    );
    for (id, e, title) in [(1146, &mut book, "Chapter"), (1147, &mut wb, "Sheet")] {
        e.action(ctrl('g'));
        t.ok(
            id,
            e.dialog.as_ref().is_some_and(|d| d.title.contains(title)),
        );
        e.update(Key::Esc);
    }
    doc.action(ctrl('g'));
    t.ok(1148, doc.dialog.is_none());
    wb.doc_mut().set_part(1);
    t.eq(
        1149,
        wb.doc()
            .table
            .as_ref()
            .unwrap()
            .value(&wb.doc().buffer, Cell::new(0, 0)),
        "b",
    );
    wb.doc_mut().set_part(9);
    t.eq(1150, reader(&wb).current, 1);
    let mut book = epub();
    let mut goal = epub();
    goal.doc_mut().set_part(1);
    goal.ensure_visible(); // rtfGoToSection clamps to the last full viewport.
    keys(&mut book, [Key::Ctrl('g'), Key::Char('2'), Key::Enter]);
    t.eq(1151, book.doc().top.line, goal.doc().top.line);
    // Rust holds the listing in memory. Assert the destination and path
    // after the same toggle in each direction.
    let mut book = epub();
    let path = book.doc().path.clone();
    book.update(Key::Alt('t'));
    t.ok(
        1152,
        reader(&book).show_listing
            && book.doc().path == path
            && book.doc().buffer.text() == "listing",
    );
    t.ok(1153, archive(&book));
    book.update(Key::Alt('t'));
    t.ok(
        1154,
        !reader(&book).show_listing
            && book.doc().path == path
            && book.doc().buffer.line(0) == "Chapter one text",
    );
    t.ok(1155, archive(&book) && archive(&wb));
    t.ok(1156, !archive(&editor("")));
    t.ok(
        1157,
        wb.menu_items(3)
            .iter()
            .all(|i| !i.label.contains("Sort") && !i.label.contains("Table View")),
    );
    t.ok(1158, has(&wb, 3, Action::Freeze));
    t.ok(1159, has(&book, 2, ctrl('g')));
    t.ok(1160, !has(&doc, 2, ctrl('g')));
    let mut e = epub();
    // One row to make all chapter starts scrollable.
    e.resize(4, 41);
    t.eq(1161, reader(&e).parts.len(), 2);
    t.eq(1162, reader(&e).current + 1, 1);
    t.ok(1169, e.status_right().contains("EPUB"));
    e.update(Key::Char('n'));
    t.eq(1163, reader(&e).current + 1, 2);
    t.eq(
        1167,
        reader(&e).parts[reader(&e).current].title.as_str(),
        "Two",
    );
    let second = e.doc().top.line;
    e.update(Key::Char('n'));
    t.eq(1164, reader(&e).current + 1, 2);
    e.update(Key::Char('p'));
    t.eq(1165, e.doc().top.line, 0);
    keys(
        &mut e,
        [
            Key::Char('n'),
            Key::Nav(Nav::Down, Mods::default()),
            Key::Char('p'),
        ],
    );
    t.eq(1166, e.doc().top.line, second);
    t.eq(1168, doc.doc().unit(), None);
    let wide = read(
        Kind::Epub,
        "wide.epub",
        vec![part(
            "章",
            "Chapter one text\nmore\nChapter two text\nand more\nthe end",
        )],
    )
    .status_right();
    t.eq(1170, width::cells(&wide), wide.chars().count());
    t.ok(1171, wide.contains("Ch 1/1"));
}
pub(crate) fn run(t: &mut Checks) {
    containers(t);
    selection(t);
    exports(t);
}

const ALL: &str = "alpha beta\ngamma delta\nepsilon";
fn formatted() -> Editor {
    read(Kind::Docx, "/tmp/f.docx", vec![part("Document", ALL)])
}
fn selected(e: &Editor) -> String {
    e.doc()
        .selection()
        .map_or_else(String::new, |_| e.doc().clipboard_text())
}
fn selection(t: &mut Checks) {
    let mut e = formatted();
    let v = Viewport {
        tab: 4,
        width: 40,
        height: 3,
        wrap: false,
    };
    e.doc_mut().fit_reader(v);
    let at = Pos::new;
    let d = e.doc();
    t.eq(1172, d.buffer.lines(), 3);
    t.eq(1173, d.buffer.line(1), "gamma delta");
    t.eq(1174, d.selection(), None);
    t.eq(1175, d.anchor, None);
    t.eq(1176, selected(&e), "");
    let a = at(0, 6);
    let b = at(0, 10);
    let c = at(2, 3);
    for (id, start, end, text) in [
        (1177, a, b, "beta"),
        (1178, a, c, "beta\ngamma delta\neps"),
        (1179, c, a, "beta\ngamma delta\neps"),
    ] {
        e.doc_mut().select(start, end);
        t.eq(id, selected(&e), text);
    }
    e.doc_mut().select(at(1, 2), at(1, 2));
    t.eq(1180, e.doc().selection(), None);
    e.doc_mut().select_all();
    t.eq(1181, selected(&e), ALL);
    e.doc_mut().select(a, b);
    e.doc_mut().move_to(b, false);
    t.eq(1182, e.doc().selection(), None);
    t.eq(1183, e.doc().buffer.clamp(at(99, 99)), at(2, 7));
    // Unsigned coordinates in Rust. Hit the upper left edge by extending
    // the caret past both bounds, using saturating movement in the reader.
    let mut e = formatted();
    let shift = |n| {
        Key::Nav(
            n,
            Mods {
                shift: true,
                ..Default::default()
            },
        )
    };
    for _ in 0..3 {
        keys(&mut e, [shift(Nav::Up), shift(Nav::Left)])
    }
    t.eq(1184, e.doc().cursor, Pos::ZERO);
    let click = |e: &mut Editor, row, col, clicks| {
        let l = e.layout();
        for pressed in [true, false] {
            e.update(Key::Mouse(Mouse {
                x: l.left + col,
                y: l.top + row,
                pressed,
                drag: false,
                clicks,
                button: Button::Left,
                mods: Mods::default(),
            }));
        }
    };
    click(&mut e, 1, 8, 2);
    t.eq(1185, selected(&e), "delta");
    let sp = at(0, 5);
    t.eq(1186, e.doc().buffer.reader_word_range(sp), (sp, sp));
    click(&mut e, 1, 4, 3);
    t.eq(1187, selected(&e), "gamma delta");
    let mut e = formatted();
    keys(&mut e, [shift(Nav::Right), shift(Nav::Right)]);
    t.eq(1188, selected(&e), "al");
    e.update(shift(Nav::Right));
    t.eq(1189, selected(&e), "alp");
    let mut e = formatted();
    e.update(shift(Nav::End));
    t.eq(1190, selected(&e), "alpha beta");
    let mut e = formatted();
    e.update(Key::Nav(
        Nav::End,
        Mods {
            shift: true,
            ctrl: true,
            alt: false,
        },
    ));
    t.eq(1191, selected(&e), ALL);
    for (id, moves, pos) in [
        (1192, vec![Nav::Down], at(1, 0)),
        (1193, vec![Nav::End, Nav::Right], at(1, 0)),
        (1194, vec![Nav::Left], at(0, 10)),
    ] {
        let mut e = formatted();
        if id == 1194 {
            e.doc_mut().select(at(1, 0), at(1, 0))
        }
        keys(&mut e, moves.into_iter().map(shift));
        t.eq(id, e.doc().cursor, pos);
    }
    let mut e = editor(r"{\rtf1\pard\li720 indented text\par}");
    e.doc_mut().show_rtf().unwrap();
    e.ensure_visible();
    let d = e.doc();
    t.ok(1195, d.formatted_line(0).is_some_and(|l| l.pad > 0));
    t.eq(1196, d.pos_in_row(d.top, 1, v), Pos::ZERO);
    t.eq(1197, d.pos_in_row(d.top, 9, v), at(0, 3));
    e.doc_mut().select(at(0, 0), at(0, 3));
    let s = screen(&e);
    let l = e.layout();
    t.eq(1198, s.cursor, Some((l.top, l.left + 9)));
    let mut e = formatted();
    e.doc_mut().fit_reader(v);
    e.doc_mut().select_all();
    e.doc_mut().fit_reader(v);
    t.eq(1200, selected(&e), ALL);
    e.doc_mut().fit_reader(Viewport { width: 20, ..v });
    t.eq(1199, e.doc().selection(), None);
    for (id, line) in [(1201, 2), (1202, 0)] {
        let mut e = formatted();
        let tall = Viewport { height: 1, ..v };
        e.doc_mut().fit_reader(tall);
        e.doc_mut().select(at(line, 0), at(line, 3));
        e.doc_mut().reveal_reader(tall);
        t.eq(id, e.doc().top.line, line);
    }
    let mut e = formatted();
    e.doc_mut().select(a, b);
    let s = screen(&e);
    let l = e.layout();
    let cell = |x: usize| &s.cells[l.top * s.cols + l.left + x];
    t.eq(1209, cell(6).ch, 'b');
    t.ok(1210, cell(6).style != cell(2).style);
    t.eq(1211, cell(0).style, cell(2).style);
    t.eq(1212, cell(10).style, cell(2).style);
    t.ok(1213, s.cursor.is_some());
    let effects = e.action(ctrl('c'));
    t.ok(
        1203,
        matches!(effects.as_slice(), [Effect::Copy]) && e.clipboard == "beta",
    );
    t.eq(1204, e.clipboard.as_str(), "beta");
    e.update(Key::Nav(Nav::Down, Mods::default()));
    t.eq(1216, selected(&e), "beta");
    e.update(Key::Esc);
    t.eq(1215, e.doc().selection(), None);
    let mut e = formatted();
    t.ok(1214, screen(&e).cursor.is_none());
    let eff = e.action(ctrl('c'));
    t.ok(
        1205,
        !eff.iter().any(|a| matches!(a, Effect::Copy)) && e.status.contains("Nothing selected"),
    );
    t.ok(1207, has(&e, 1, ctrl('c')) && has(&e, 1, ctrl('a')));
    t.ok(1208, !has(&e, 1, ctrl('x')) && !has(&e, 1, ctrl('v')));
    e.action(ctrl('a'));
    t.eq(1206, selected(&e), ALL);
}

// A single Effect::Save asks the driver to check a stamp and choose
// between ordinary IO and Reader::export. Verify the resulting files,
// path, target and source bytes at each transition.
fn exports(t: &mut Checks) {
    use crate::{
        app::{Jobs, apply},
        dialog::{Field, Kind as Dialog},
        formats::{office, zip::original_archive::package},
        original::Scratch,
    };
    use std::{fs, io::Cursor, path::Path};
    let tmp = Scratch::new();
    let source = tmp.file("book.xlsx", "untouched");
    let proposed = tmp.0.join("book-Data.csv");
    let workbook = || {
        read(
            Kind::Xlsx,
            source.to_str().unwrap(),
            vec![
                Section::text("Data", "a,\"b,c\""),
                Section::text("Q1/Q2", "z"),
            ],
        )
    };
    let mut jobs = Jobs::default();
    let mut e = workbook();
    let field = |e: &Editor| {
        e.dialog
            .as_ref()
            .map(|d| d.value(0).to_string())
            .unwrap_or_default()
    };
    let request = |e: &mut Editor| {
        e.update(Key::CtrlShift('s'));
        field(e)
    };
    let submitted = |fx: &[Effect], p: &Path| matches!(fx,[Effect::Save(path,_)] if path==p);
    let ask = |e: &mut Editor, path: &Path| {
        e.update(Key::CtrlShift('s'));
        e.dialog.as_mut().unwrap().fields[0] = Field::new("Path:", path.to_str().unwrap());
        e.update(Key::Enter)
    };
    let export = |e: &Editor| {
        e.dialog
            .as_ref()
            .is_some_and(|d| d.title.contains("Export"))
    };
    t.ok(1364, Path::new(&request(&mut e)) == proposed);
    t.eq(1365, reader(&e).export().text(), "a,\"b,c\"");
    t.ok(1375, export(&e));
    let effects = e.update(Key::Enter);
    t.ok(1376, submitted(&effects, &proposed));
    t.ok(
        1379,
        !proposed.exists() && fs::read(&source).unwrap() == b"untouched",
    );
    apply(&mut e, effects, &mut jobs);
    t.ok(
        1377,
        fs::read(&proposed).is_ok_and(|b| b == b"a,\"b,c\"\n") && e.status.contains("Exported"),
    );
    t.ok(
        1378,
        fs::read(&source).unwrap() == b"untouched" && e.doc().stamp.is_none(),
    );
    t.ok(1380, e.doc().path.as_ref() == Some(&source));
    t.ok(1381, reader(&e).sheet() && e.doc().table.is_some());
    e.doc_mut().set_part(1);
    t.ok(
        1366,
        Path::new(&request(&mut e)) == tmp.0.join("book-Q1_Q2.csv"),
    );
    t.eq(1367, reader(&e).export().text(), "z");
    let doc = |a: &str, b: &str| {
        let body = format!(
            "<w:document><w:body><w:p><w:r><w:t>{a}</w:t></w:r></w:p><w:p><w:r><w:t>{b}</w:t></w:r></w:p></w:body></w:document>"
        );
        let mut d = Document::reader(
            office::open(Cursor::new(package(&[("word/document.xml", &body)]))).unwrap(),
        );
        d.path = Some(tmp.0.join("report.docx"));
        let mut e = editor("");
        e.loaded(d);
        e
    };
    let mut report = doc("First para", "Second para");
    t.ok(
        1368,
        Path::new(&request(&mut report)) == tmp.0.join("report.txt"),
    );
    let effects = report.update(Key::Enter);
    apply(&mut report, effects, &mut jobs);
    t.eq(
        1369,
        fs::read_to_string(tmp.0.join("report.txt")).unwrap(),
        "First para\n\nSecond para\n\n",
    );
    let mut raw = editor(r"{\rtf1 hi}");
    raw.doc_mut().path = Some(tmp.0.join("x.rtf"));
    raw.update(Key::Alt('t'));
    request(&mut raw);
    t.ok(1370, raw.doc().is_rtf_preview() && !export(&raw));
    let mut plain = editor("hello");
    request(&mut plain);
    t.ok(1371, !export(&plain));
    let mut picture = super::original_picture_ui::picture("/tmp/x.png", "PNG", 1, 1, false);
    let name = request(&mut picture);
    t.ok(1372, !export(&picture));
    t.ok(
        1373,
        picture
            .dialog
            .as_ref()
            .is_some_and(|d| d.kind == Dialog::PictureSaveAs),
    );
    t.eq(1374, name, "/tmp/x-copy.png");
    let a = tmp.file("a.txt", "hi");
    let b = tmp.0.join("b.txt");
    let txt = || {
        let mut e = editor("hi");
        e.doc_mut().path = Some(a.clone());
        e
    };
    let mut text = txt();
    let fx = ask(&mut text, &a);
    t.ok(1382, submitted(&fx, &a));
    t.ok(
        1383,
        fs::read(&a).unwrap() == b"hi" && text.doc().stamp.is_none(),
    );
    let fx = ask(&mut text, &b);
    let save = submitted(&fx, &b);
    apply(&mut text, fx, &mut jobs);
    t.ok(1384, save && fs::read(&b).is_ok_and(|s| s == b"hi\n"));
    t.ok(1385, text.doc().path.as_ref() == Some(&b));
    let conflict = |mut e: Editor, path: &Path| {
        let fx = ask(&mut e, path);
        apply(&mut e, fx, &mut Jobs::default());
        e
    };
    let mut no = conflict(txt(), &b);
    t.ok(
        1386,
        matches!(no.dialog.as_ref().map(|d|&d.kind),Some(Dialog::Overwrite(p,_)) if p==&b),
    );
    let fx = no.update(Key::Enter);
    t.eq(1387, fx.len(), 0);
    t.ok(1388, no.doc().path.as_ref() == Some(&a));
    t.ok(1389, no.dialog.is_none() && fx.is_empty());
    let mut esc = conflict(txt(), &b);
    t.ok(
        1390,
        esc.update(Key::Esc).is_empty() && esc.doc().path.as_ref() == Some(&a),
    );
    let replace = |e: &mut Editor| {
        e.update(Key::Nav(Nav::Left, Mods::default()));
        e.update(Key::Enter)
    };
    let mut yes = conflict(txt(), &b);
    let fx = replace(&mut yes);
    t.ok(1391, submitted(&fx, &b));
    apply(&mut yes, fx, &mut jobs);
    t.ok(
        1392,
        yes.doc().path.as_ref() == Some(&b) && yes.dialog.is_none(),
    );
    let target = tmp.file("out.csv", "previous");
    let mut exp = conflict(workbook(), &target);
    let fx = replace(&mut exp);
    let save = submitted(&fx, &target);
    apply(&mut exp, fx, &mut jobs);
    t.ok(1393, save && fs::read(&target).unwrap() == b"a,\"b,c\"\n");
    t.ok(1394, exp.doc().path.as_ref() == Some(&source));
    let mut same = workbook();
    let fx = ask(&mut same, &source);
    t.eq(1395, fx.len(), 0);
    apply(&mut same, fx, &mut jobs);
    t.ok(
        1396,
        same.status.contains("came from") && fs::read(&source).unwrap() == b"untouched",
    );
    for (id, e, label) in [
        (1397, workbook(), "CSV"),
        (1398, report, "Text"),
        (1399, txt(), "Save"),
    ] {
        t.ok(
            id,
            e.menu_items(0)
                .iter()
                .any(|i| i.action == Action::Key(Key::CtrlShift('s')) && i.label.contains(label)),
        );
    }
    // The Rust export buffer stores its final newline separately on disk.
    let paragraphs = doc("First", "Second");
    let projected = Document::new(reader(&paragraphs).export(), Default::default());
    t.eq(
        1459,
        format!(
            "{}{}",
            projected.buffer.text(),
            if projected.format.final_newline {
                "\n"
            } else {
                ""
            }
        ),
        "First\n\nSecond\n\n",
    );
    t.ok(
        1460,
        Reader::new(Kind::Rtf, vec![Section::text("", "")])
            .export()
            .is_empty(),
    );
}
