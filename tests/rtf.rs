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
