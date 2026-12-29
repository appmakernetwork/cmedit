//! An RTF preview and the source editor are views of the same file.
use cmedit_rs::{
    buffer::{Buffer, Pos},
    document::{Document, Edit, Eol, Format, Stamp},
    editor::{Editor, Effect},
    file,
    input::Key,
    persistence::Journal,
};
use std::{path::PathBuf, time::UNIX_EPOCH};

const TOGGLE: Key = Key::Alt('t');
const BODY: &str = "{\\rtf1\\ansi{\\colortbl;\\red220\\green100\\blue190;}\\cf1 Hello\\par\n{\\pict\\pngblip 0ABCDEF1}World}";
fn source() -> Document {
    let mut d = Document::new(
        Buffer::new(BODY),
        Format {
            bom: true,
            eol: Eol::CrLf,
            final_newline: false,
        },
    );
    d.path = Some(PathBuf::from("/work/doc.rtf"));
    d
}
fn changed() -> Editor {
    let mut d = source();
    d.cursor = Pos::new(0, d.buffer.line(0).find("Hello").unwrap());
    d.insert("New ", Edit::Other);
    let mut e = Editor::new(25, 80, Default::default());
    e.loaded(d);
    e.update(TOGGLE);
    e
}
fn raw(d: &Document) -> String {
    let mut out = vec![];
    file::encode(d, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}
fn original() -> String {
    format!("\u{feff}{}", BODY.replace('\n', "\r\n"))
}
fn expected() -> String {
    original().replace("Hello", "New Hello")
}
fn stamp() -> Stamp {
    Stamp {
        modified: UNIX_EPOCH,
        len: expected().len() as u64,
    }
}

#[test]
fn unsaved_toggle_undo_redo_save_and_save_as_keep_the_markup() {
    let mut e = changed();
    assert!(e.doc().is_rtf_preview() && e.doc().modified() && e.doc().readonly);
    assert_eq!(e.doc().buffer.text(), "New Hello\nWorld");
    assert_eq!(raw(e.doc()), expected());
    let id = e.doc().id;
    e.update(Key::Ctrl('z'));
    assert!(!e.doc().modified());
    assert_eq!(e.doc().buffer.text(), "Hello\nWorld");
    assert_eq!(raw(e.doc()), original());
    e.update(Key::Ctrl('y'));
    assert!(e.doc().modified());
    assert_eq!(e.doc().buffer.text(), "New Hello\nWorld");
    assert_eq!(
        e.update(Key::Ctrl('s')),
        [Effect::Save("/work/doc.rtf".into(), None)]
    );
    e.saved("/work/doc.rtf".into(), stamp());
    assert!(e.doc().is_rtf_preview() && !e.doc().modified() && e.doc().readonly);
    e.update(Key::CtrlShift('s'));
    assert_eq!(e.dialog.as_ref().unwrap().value(0), "/work/doc.rtf");
    e.update(Key::Esc);
    e.saved("/work/new.rtf".into(), stamp());
    assert_eq!(raw(e.doc()), expected());
    e.update(TOGGLE);
    assert!(!e.doc().readonly && !e.doc().modified());
    assert_eq!(e.doc().name(), "new.rtf");
    assert_eq!(e.doc().id, id);
    assert_eq!(raw(e.doc()), expected());
    assert_eq!(e.doc().cursor, Pos::new(0, BODY.find("Hello").unwrap() + 4));
}

#[test]
fn save_all_has_source_roots_and_does_not_erase_a_newer_edit() {
    let mut e = changed();
    let Some(Effect::Batch(mut tasks)) = e.save_all(false).pop() else {
        panic!("batch missing")
    };
    assert_eq!(tasks.len(), 1);
    let task = tasks.pop().unwrap();
    assert_eq!(task.buffer.text(), BODY.replace("Hello", "New Hello"));
    assert!(task.format.bom && !task.format.final_newline && task.format.eol == Eol::CrLf);
    e.update(TOGGLE);
    e.update(Key::Char('X'));
    e.update(TOGGLE);
    e.batch_done(vec![(task, Ok(stamp()))]);
    assert!(e.doc().is_rtf_preview() && e.doc().modified());
    assert_eq!(e.doc().stamp, Some(stamp()));
    assert_eq!(e.doc().buffer.text(), "New XHello\nWorld");
    e.update(Key::Ctrl('z'));
    assert!(!e.doc().modified());
    assert_eq!(raw(e.doc()), expected());
    e.update(TOGGLE);
    assert_eq!(e.doc().stamp, Some(stamp()));
}

#[test]
fn a_recovery_or_reload_refreshes_the_view_and_undo_restores_the_source() {
    let e = changed();
    let record = Journal::capture(e.doc());
    assert!(!record.readonly);
    assert!(record.buffer.text().contains(r"\pict\pngblip"));
    let mut view = source();
    view.show_rtf().unwrap();
    view.recover(record);
    assert_eq!(view.buffer.text(), "New Hello\nWorld");
    assert_eq!(raw(&view), expected());
    assert!(view.modified() && view.is_rtf_preview());
    view.reload(source());
    assert_eq!(view.buffer.text(), "Hello\nWorld");
    assert!(!view.modified());
    assert!(view.undo(false));
    assert_eq!(raw(&view), expected());
    assert_eq!(view.buffer.text(), "New Hello\nWorld");
    assert!(view.modified());
}

#[test]
fn readonly_markup_protects_the_path_and_edit_actions_guard_the_projection() {
    let mut d = source();
    d.readonly = true;
    d.show_rtf().unwrap();
    let mut e = Editor::new(24, 80, Default::default());
    e.loaded(d);
    assert!(e.update(Key::Ctrl('s')).is_empty());
    for key in [Key::Char('a'), Key::Backspace, Key::Ctrl('x'), Key::Enter] {
        e.update(key);
        assert!(!e.doc().modified());
        assert_eq!(raw(e.doc()), original());
    }
    e.update(TOGGLE);
    assert!(e.doc().readonly);
}

use cmedit_rs::{
    input::{Button, Mods, Mouse, Nav},
    render::{Screen, Style, draw},
};

fn preview(src: &str, rows: usize, cols: usize) -> Editor {
    let mut d = Document::new(
        Buffer::new(src),
        Format {
            final_newline: false,
            ..Default::default()
        },
    );
    d.path = Some("ordinary.rtf".into());
    d.show_rtf().unwrap();
    let mut e = Editor::new(rows, cols, Default::default());
    e.config.vertical_bar = false;
    e.loaded(d);
    assert!(!e.layout().view.wrap);
    e
}
fn mouse(x: usize, y: usize, clicks: u8, drag: bool) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        clicks,
        drag,
        mods: Default::default(),
        button: Button::Left,
        pressed: true,
    })
}

#[test]
fn centred_and_indented_text_shares_cell_geometry_with_click_drag_and_caret() {
    let mut e = preview(
        r"{\rtf1{\colortbl;\red218\green90\blue123;}\qc\fs36\cf1 Book\par\plain\pard\li480\fi-240 \i 界\tab z\line word\page\pard\qr End\par}",
        14,
        32,
    );
    e.config.whitespace = true;
    e.config.tab_width = 4;
    e.ensure_visible();
    let mut s = Screen::default();
    draw(&e, &mut s);
    assert_eq!(s.line_text(1).trim_end(), "              Book");
    assert_eq!(s.line_text(3).trim_end(), "    word");
    assert_eq!(s.line_text(4), "─".repeat(32));
    assert_eq!(
        s.line_text(5).trim_end(),
        "                             End"
    );
    assert!(s.cursor.is_none());
    let Style::Rich(style, Some([218, 90, 123])) = s.cells[s.cols + 14].style else {
        panic!("expected document colour")
    };
    assert!(style.bold);
    assert_eq!(s.cells[2 * s.cols + 2].ch, '界');
    assert_eq!(s.cells[2 * s.cols + 2].style, s.cells[2 * s.cols + 3].style);
    assert_eq!(s.cells[2 * s.cols + 6].ch, 'z');
    e.update(mouse(0, 2, 1, false));
    e.update(mouse(6, 2, 1, true));
    assert_eq!(e.doc().clipboard_text(), "界\t");
    draw(&e, &mut s);
    assert_eq!(s.cursor, Some((2, 6)));
    assert_eq!(s.cells[2 * s.cols + 3].style, Style::Selected);
    e.update(mouse(4, 3, 3, false));
    assert_eq!(e.doc().clipboard_text(), "word");
    e.update(mouse(16, 1, 2, false));
    assert_eq!(e.doc().clipboard_text(), "Book");
    e.update(mouse(10, 1, 1, false));
    assert_eq!(e.doc().cursor, Pos::ZERO);
    assert!(e.update(Key::Ctrl('c')).is_empty());
    assert!(e.status.contains("Nothing selected"));
}

#[test]
fn a_reader_scrolls_without_changing_selected_text_and_shift_reveals_the_caret() {
    let text = format!(r"{{\rtf1 {}}}", r"first\par ab\par third\par ".repeat(20));
    let mut e = preview(&text, 10, 40);
    e.update(mouse(3, 1, 1, false));
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    e.update(Key::Nav(Nav::Down, shift));
    assert_eq!(e.doc().clipboard_text(), "st\nab");
    e.update(Key::Nav(Nav::Down, shift));
    assert_eq!(e.doc().cursor, Pos::new(2, 2));
    e.update(Key::Char(' '));
    assert_eq!(e.doc().top.line, 7);
    assert_eq!(e.doc().clipboard_text(), "st\nab\nth");
    e.update(Key::Nav(Nav::End, Default::default()));
    assert_eq!(e.doc().top.line, 53);
    assert_eq!(e.doc().reading_position().line, 53);
    assert!(
        e.status_right()
            .contains("Ln 54 of 60   3 lines sel   60 paras")
    );
    assert_eq!(e.update(Key::Ctrl('c')), [Effect::Copy]);
    assert_eq!(e.clipboard, "st\nab\nth");
    e.update(Key::Nav(Nav::Left, shift));
    assert_eq!(e.doc().top.line, 2);
    assert_eq!(e.doc().cursor, Pos::new(2, 1));
    e.update(Key::Esc);
    assert!(e.doc().anchor.is_none());
    e.update(Key::Nav(Nav::Home, Default::default()));
    e.update(Key::Ctrl('a'));
    assert_eq!(e.doc().top.line, 0);
    assert_eq!(e.doc().clipboard_text().lines().count(), 60);
    assert_eq!(raw(e.doc()), text);
}

#[test]
fn search_uses_original_paragraphs_but_copy_and_selection_use_visible_rows() {
    let text = r"{\rtf1\li480 abcdefghijklmnopqrstuvwx\par\pard one two three four five six seven eight\par \b final\par}";
    let mut e = preview(text, 7, 16);
    assert_eq!(e.doc().buffer.line(0), "abcdefghijkl");
    assert_eq!(e.doc().buffer.line(1), "mnopqrstuvwx");
    e.search.term = "ijkl".into();
    e.find(false, true);
    assert_eq!(e.doc().clipboard_text(), "ijkl");
    e.search.term = "klmnop".into();
    e.find(false, true);
    assert_eq!(e.doc().clipboard_text(), "kl\nmnop");
    e.search.term = "final".into();
    e.find(false, true);
    assert_eq!(e.doc().clipboard_text(), "final");
    let row = e.doc().cursor.line - e.doc().top.line + 1;
    assert!(row <= e.layout().view.height);
    e.update(Key::Esc);
    let mut s = Screen::default();
    draw(&e, &mut s);
    assert!(matches!(s.cells[row*s.cols].style,Style::Rich(style,None) if style.bold));
    e.update(mouse(0, row, 1, false));
    e.update(mouse(3, row, 1, true));
    assert_eq!(e.doc().clipboard_text(), "fin");
    e.resize(15, 16);
    assert!(
        e.doc().anchor.is_some(),
        "height alone must not change the lines"
    );
    e.resize(15, 60);
    assert!(e.doc().anchor.is_none());
    e.update(mouse(5, row, 1, true));
    assert!(e.doc().anchor.is_none(), "no stale drag after reflow");
    assert_eq!(e.doc().buffer.lines(), 3);
    e.update(Key::Ctrl('a'));
    assert_eq!(
        e.doc().clipboard_text(),
        "abcdefghijklmnopqrstuvwx\none two three four five six seven eight\nfinal"
    );
    assert!(!e.doc().modified());
    assert_eq!(raw(e.doc()), text);
}
