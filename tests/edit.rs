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
fn wrapped_arrow_at_the_edge_keeps_the_exact_character() {
    let mut e = editor();
    e.config.wrap = true;
    type_keys(&mut e, "\u{300}\x1b[H \x1b[A");
    assert_eq!(e.doc().cursor, Pos::new(0, 1));
    type_keys(&mut e, "\x01\x1b[B");
    assert_eq!(e.doc().cursor, Pos::new(0, 2));
    assert_eq!(e.doc().selection(), None);
}

#[test]
fn wrapped_space_indent_uses_the_visual_tab_stop() {
    let mut e = Editor::new(12, 10, Default::default());
    e.config.wrap = true;
    e.config.spaces = true;
    type_keys(&mut e, "alpha betax");
    assert_eq!(e.doc().desired, 5);
    e.update(Key::Tab);
    assert_eq!(e.doc().buffer.text(), "alpha betax   ");
    assert_eq!(e.doc().desired, 8);
}

#[test]
fn wrap_navigation_keeps_whole_lines_and_supports_taller_paragraphs() {
    let mut e = Editor::new(6, 13, Default::default());
    e.config.wrap = true;
    e.update(Key::Paste("one two three\nsecond\nthird".into()));
    assert_eq!((e.doc().top.line, e.doc().top.segment), (1, 0));
    type_keys(&mut e, "\x1b[1;5A");
    assert_eq!(e.doc().top.line, 0);
    assert_eq!(e.doc().cursor, Pos::new(2, 5));
    type_keys(&mut e, "\x1b[1;7B");
    assert_eq!(e.doc().top.line, 1);
    assert_eq!(e.doc().buffer.text(), "one two three\nsecond\nthird");
    e.update(Key::Paste("\n".to_owned() + &"word ".repeat(1000)));
    let d = e.doc();
    let v = e.layout().view;
    assert_eq!(d.top.line, 3);
    assert!(d.top.segment > 0);
    assert_eq!(d.step_row(d.top, 2, v), d.row_at(d.cursor, v));
}

#[test]
fn wrap_round_trip_restores_the_horizontal_scroll_position() {
    let mut e = Editor::new(12, 18, Default::default());
    e.update(Key::Paste("0123 4567 89ab cdef ghij".into()));
    let left = e.doc().left;
    assert!(left > 0);
    type_keys(&mut e, "\x1bz");
    assert_eq!(e.status, "Word wrap on");
    let mut screen = cmedit_rs::render::Screen::default();
    cmedit_rs::render::draw(&e, &mut screen);
    assert!(screen.line_text(1).starts_with("0123"));
    type_keys(&mut e, "\x1bz");
    assert_eq!(e.status, "Word wrap off");
    assert_eq!(e.doc().left, left);
}

#[test]
fn scrolling_to_a_short_line_then_copying_does_not_pan() {
    let mut e = Editor::new(6, 9, Default::default());
    e.config.tab_width = 8;
    e.config.spaces = true;
    e.update(Key::Paste("a\nshort\n0123456789abcdef".into()));
    type_keys(&mut e, "\x1b[1;5A");
    assert_eq!(e.doc().cursor, Pos::new(1, 5));
    let left = e.doc().left;
    assert!(left > 6);
    type_keys(&mut e, "\x03\x19\x1d");
    assert_eq!(e.clipboard, "short\n");
    assert_eq!(e.doc().left, left);
    e.update(Key::Tab);
    assert_eq!(e.doc().left, 6);
    assert_eq!(e.doc().buffer.line(1), "short   ");
}

#[test]
fn deletion_cannot_leave_an_anchor_past_the_end_of_a_line() {
    let mut e = editor();
    e.doc_mut().path = Some("sample.py".into());
    type_keys(&mut e, "\x01\x1f\x7f");
    assert_eq!(e.doc().buffer.text(), "#");
    assert!(e.doc().selection().is_none());
    type_keys(&mut e, "ab");
    assert_eq!(e.doc().buffer.text(), "#ab");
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

#[test]
fn reference_comment_toggling() {
    let mut e = editor();
    e.doc_mut().path = Some("demo.py".into());
    e.update(Key::Paste("    a = 1\n\n        b = 2\n    # c = 3".into()));
    type_keys(&mut e, "\x01\x1f");
    assert_eq!(
        e.doc().buffer.text(),
        "    # a = 1\n\n    #     b = 2\n    # # c = 3"
    );
    type_keys(&mut e, "\x1f");
    assert_eq!(
        e.doc().buffer.text(),
        "    a = 1\n\n        b = 2\n    # c = 3"
    );
    e.doc_mut().path = Some("p.html".into());
    e.update(Key::Paste("  <p>hello</p>".into()));
    type_keys(&mut e, "\x1b[47;5u");
    assert_eq!(e.doc().buffer.text(), "  <!-- <p>hello</p> -->");
    type_keys(&mut e, "\x1f");
    assert_eq!(e.doc().buffer.text(), "  <p>hello</p>");
}

#[test]
fn reference_completions() {
    let mut e = editor();
    type_keys(&mut e, "banana band bandit\rba\x00");
    assert_eq!(
        e.completion.as_ref().unwrap().words,
        ["banana", "band", "bandit"]
    );
    type_keys(&mut e, "\x1b[B\r");
    assert_eq!(e.doc().buffer.line(1), "band");
    type_keys(&mut e, "\x1a\x00nd");
    assert_eq!(e.completion.as_ref().unwrap().words, ["bandit"]);
    type_keys(&mut e, "\t");
    assert_eq!(e.doc().buffer.line(1), "bandit");
}

#[test]
fn one_whole_file_reload_checkpoint() {
    let mut d = cmedit_rs::file::decode(b"first\n").unwrap();
    for n in 0..30 {
        let new = cmedit_rs::file::decode(format!("version {n}\r\n").as_bytes()).unwrap();
        d.reload(new);
        assert_eq!(d.history_depths(), (1, 0));
        assert!(d.undo(false));
        assert!(d.modified());
        assert!(d.undo(true));
        assert!(!d.modified());
    }
    d.reload(cmedit_rs::file::decode(b"version 29\r\n").unwrap());
    assert_eq!(d.history_depths(), (1, 0));
}

#[test]
fn blocked_line_moves_retain_the_target_column() {
    let mut e = editor();
    type_keys(&mut e, "abcdef\rx\x1b[A\x1b[F\x01\x1b[1;3A\x1b[1;2A");
    assert_eq!(e.doc().desired, 6);
    assert_eq!(e.doc().cursor, Pos::new(0, 6));
    assert_eq!(e.doc().selection(), Some((Pos::ZERO, Pos::new(0, 6))));
    type_keys(&mut e, "\x1b[B\x1bj\x1b[A");
    assert_eq!(e.doc().cursor, Pos::new(0, 6));
}

#[test]
fn reference_whole_line_cut_endpoints_and_clipboard() {
    let mut e = editor();
    type_keys(&mut e, "a\rb\x18");
    assert_eq!(e.clipboard, "b\n");
    assert_eq!(e.doc().buffer.text(), "a\nb");
    assert_eq!(e.doc().cursor, Pos::start(1));
    type_keys(&mut e, "\x1b[A\x0b");
    assert_eq!(e.clipboard, "a\n");
    assert_eq!(e.doc().buffer.text(), "b");
    type_keys(&mut e, "\x18");
    assert!(e.doc().buffer.is_empty());
    assert_eq!(e.clipboard, "b\n");
}

#[test]
fn cut_after_outdent_preserves_the_remaining_line_selection() {
    for key in ['k', 'x'] {
        let mut e = editor();
        type_keys(&mut e, "\r\t界\x1b[1;2D\x1b[Z");
        assert_eq!(e.doc().selection(), None);
        assert_eq!(e.update(Key::Ctrl(key)), vec![Effect::Copy]);
        assert_eq!(e.clipboard, "界\n");
        assert_eq!(e.doc().selection(), Some((Pos::start(1), Pos::new(1, 1))));
        type_keys(&mut e, "a");
        assert_eq!(e.doc().buffer.text(), "\na");
        e.update(Key::Ctrl('z'));
        assert_eq!(e.doc().selection(), Some((Pos::start(1), Pos::new(1, 1))));
        e.update(Key::Ctrl('z'));
        assert_eq!(e.doc().cursor, Pos::new(1, 1));
        assert_eq!(e.doc().selection(), None);
    }
}

#[test]
fn cutting_a_deleted_line_does_not_select_a_different_row() {
    let mut e = editor();
    type_keys(&mut e, "\rnext\x1b[A\t界\x1b[1;2D\x1b[Z\x0bx");
    assert_eq!(e.doc().buffer.text(), "xnext");
}

fn filter_task(e: &mut Editor) -> cmedit_rs::editor::Filter {
    e.action(cmedit_rs::menu::Action::Filter);
    e.update(Key::Paste("sort".into()));
    let Some(Effect::Filter(task)) = e.update(Key::Enter).pop() else {
        panic!("filter did not start")
    };
    task
}
#[test]
fn filtered_selection_is_one_edit_and_respects_final_newline() {
    let mut e = editor();
    type_keys(&mut e, "雪one");
    e.doc_mut().select(Pos::new(0, 1), Pos::new(0, 4));
    let task = filter_task(&mut e);
    assert!(!task.newline);
    e.filter_done(task, Ok("ONE\r\n".into()));
    assert_eq!(e.doc().buffer.text(), "雪ONE");
    assert_eq!(e.doc().clipboard_text(), "ONE");
    e.update(Key::Ctrl('z'));
    assert_eq!(e.doc().buffer.text(), "雪one")
}
#[test]
fn stale_filter_answers_never_replace_another_version_or_view() {
    let mut e = editor();
    type_keys(&mut e, "base");
    let task = filter_task(&mut e);
    type_keys(&mut e, "!");
    e.filter_done(task, Ok("changed".into()));
    assert_eq!(e.doc().buffer.text(), "base!");
    let task = filter_task(&mut e);
    e.update(Key::Ctrl('n'));
    e.filter_done(task, Ok("changed".into()));
    assert!(e.doc().buffer.is_empty());
    let task = filter_task(&mut e);
    e.doc_mut().readonly = true;
    e.filter_done(task, Ok("changed".into()));
    assert!(e.doc().buffer.is_empty());
    assert!(
        !e.menu_items(1)
            .iter()
            .any(|i| i.action == cmedit_rs::menu::Action::Filter)
    )
}

#[test]
fn streaming_rows_match_indexed_reads_and_respect_byte_and_stop_limits() {
    use cmedit_rs::buffer::Buffer;
    for body in [
        String::new(),
        "\n\n".into(),
        "a".repeat(4095) + "\n\n雪\nend\n",
        format!(
            "{}\n{}\nrow\n{}\n",
            "🍋".repeat(2048),
            "x".repeat(65537),
            "z".repeat(7)
        ),
        "abc\n".repeat(2000) + "tail",
    ] {
        let mut b = Buffer::new(&body);
        for edited in [false, true] {
            if edited {
                b.replace(Pos::ZERO, Pos::ZERO, "月\nstart");
            }
            for cap in [0, 3, 4096, 8192, 65536, usize::MAX] {
                let mut rows = 0;
                assert!(b.visit_lines(
                    cap,
                    || false,
                    |i, text| {
                        let expected = b.line(i);
                        assert_eq!(i, rows);
                        assert_eq!(text, (expected.len() <= cap).then_some(expected.as_ref()));
                        rows += 1;
                        true
                    }
                ));
                assert_eq!(rows, b.lines());
            }
            let mut count = 0;
            assert!(!b.visit_lines(
                64,
                || false,
                |_, _| {
                    count += 1;
                    false
                }
            ));
            assert_eq!(count, 1);
        }
    }
    let checks = std::cell::Cell::new(0);
    assert!(!Buffer::new(&"λ".repeat(50000)).visit_lines(
        1024,
        || {
            checks.set(checks.get() + 1);
            checks.get() == 3
        },
        |_, _| panic!("should stop inside first row")
    ));
    assert_eq!(checks.get(), 3);
}
