use cmedit_rs::{
    buffer::Pos,
    document::Edit,
    editor::{Editor, Effect},
    input::{Decoder, Key},
};

fn editor() -> Editor {
    Editor::new(24, 80, Default::default())
}
fn type_keys(e: &mut Editor, s: &str) {
    for key in Decoder::default().feed(s.as_bytes(), true) {
        e.update(key);
    }
}

#[test]
fn selection_copy_and_undo() {
    let mut e = editor();
    type_keys(&mut e, "hi\x01");
    assert_eq!(e.doc().selection(), Some((Pos::ZERO, Pos::new(0, 2))));
    assert_eq!(e.update(Key::Ctrl('c')), vec![Effect::Copy]);
    assert_eq!(e.clipboard, "hi");
    type_keys(&mut e, "hi");
    assert_eq!(e.doc().buffer.text(), "hi");
    e.update(Key::Ctrl('z'));
    assert_eq!(e.doc().buffer.text(), "h");
    e.update(Key::Ctrl('z'));
    assert_eq!(e.doc().buffer.text(), "hi");
    assert!(e.doc().selection().is_some());
    e.update(Key::Ctrl('z'));
    assert!(!e.doc().modified());
}

#[test]
fn no_phantom_selection_after_extending_back() {
    let mut e = editor();
    type_keys(&mut e, "a\x1b[1;2D\x1b[1;2Cbc");
    assert_eq!(e.doc().buffer.text(), "abc");
}

#[test]
fn bounded_history_and_saved_content() {
    let mut e = editor();
    let d = e.doc_mut();
    d.insert("original", Edit::Other);
    d.mark_saved();
    d.select_all();
    d.insert("original", Edit::Other);
    assert!(!d.modified());
    for _ in 0..1500 {
        d.insert("a", Edit::Other);
    }
    assert_eq!(d.history_depths(), (1000, 0));
    for _ in 0..1000 {
        assert!(d.undo(false))
    }
    assert!(!d.undo(false));
    assert_eq!(d.history_depths(), (0, 1000));
    d.insert("x", Edit::Other);
    assert_eq!(d.history_depths(), (1, 0));
}

#[test]
fn read_only_is_guarded() {
    let mut e = editor();
    type_keys(&mut e, "a\rb");
    e.doc_mut().readonly = true;
    type_keys(&mut e, "\x01\x18\x7f\x1b[3~q\x1b[Z\x1a\x04\x1bj\x1b[1;3A");
    assert_eq!(e.doc().buffer.text(), "a\nb");
}

#[test]
fn desired_display_column_across_short_rows() {
    let mut e = editor();
    e.update(Key::Paste("界ab\nz\n\tend".into()));
    type_keys(&mut e, "\x1b[1;5H\x1b[F\x1b[B\x1b[B");
    assert_eq!(e.doc().cursor, Pos::new(2, 1));
}
