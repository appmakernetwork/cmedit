use cmedit_rs::{
    buffer::{Buffer, Pos},
    csv::{Cell, Structure, Table, column_name},
    document::{Document, Format},
    editor::Editor,
    input::{Decoder, Key},
};

fn editor(name: &str, text: &str) -> Editor {
    let mut d = Document::new(Buffer::new(text), Format::default());
    d.path = Some(name.into());
    let mut e = Editor::new(24, 100, Default::default());
    e.loaded(d);
    e
}
fn keys(e: &mut Editor, s: &str) {
    for k in Decoder::default().feed(s.as_bytes(), true) {
        e.update(k);
    }
}

#[test]
fn reference_csv() {
    let mut b = Buffer::new("a,b,c\n1,2,3");
    let mut t = Table::build(&b, ',').unwrap();
    assert_eq!((t.rows(), t.cols()), (2, 3));
    assert_eq!(t.value(&b, Cell::new(1, 1)), "2");
    t.set(&mut b, Cell::default(), "QZ").unwrap();
    assert_eq!(t.value(&b, Cell::default()), "QZ");
    t.current = Cell::new(0, 1);
    t.structure(&mut b, Structure::Row(true)).unwrap();
    assert_eq!(t.rows(), 3);
    t.structure(&mut b, Structure::DeleteCol).unwrap();
    assert_eq!(t.value(&b, Cell::new(0, 1)), "c");
    assert_eq!(column_name(25), "Z");
    assert_eq!(column_name(26), "AA");
    assert_eq!(column_name(702), "AAA");
}
#[test]
fn clipboard_uses_canonical_fields_but_pads_only_the_selected_rectangle() {
    let raw = "\"a\",\"b\",\"c,d\",\"e\"\nβ,\"line\nbreak\"\nsolo";
    let buffer = Buffer::new(raw);
    let mut table = Table::build(&buffer, ',').unwrap();
    table.anchor = Some(Cell::new(0, 1));
    table.current = Cell::new(2, 3);
    assert_eq!(
        table.copy(&buffer).unwrap(),
        "b,\"c,d\",e\n\"line\nbreak\",,\n,,"
    );
    assert_eq!(
        table.serialized(&buffer).to_string(),
        "a,b,\"c,d\",e\nβ,\"line\nbreak\"\nsolo"
    );
    assert_eq!(
        table.serialized(&buffer).position(Cell::new(0, 2)),
        Pos::new(0, 4)
    );
    assert_eq!(buffer.text(), raw);
}

#[test]
fn quoted_newlines_and_roundtrip() {
    let mut b = Buffer::new("\"x,y\",\"line\nbreak\",z\n\"a\"\"b\",two,3");
    let mut t = Table::build(&b, ',').unwrap();
    assert_eq!(t.rows(), 2);
    assert_eq!(t.height(0), 2);
    assert_eq!(t.first_line(1), 2);
    assert_eq!(t.value(&b, Cell::new(0, 0)), "x,y");
    assert_eq!(t.value(&b, Cell::new(0, 1)), "line\nbreak");
    assert_eq!(t.value(&b, Cell::new(1, 0)), "a\"b");
    t.set(&mut b, Cell::new(0, 1), "a\nb\nc\nd").unwrap();
    assert_eq!(t.first_line(1), 4);
    assert_eq!(t.height(0), 3);
    assert_eq!(t.line_count(0), 4);
    t.current = Cell::new(0, 2);
    let pos = t.text_position(&b);
    assert_eq!(pos, Pos::new(3, 3));
    t.goto_text(&b, pos);
    assert_eq!(t.current, Cell::new(0, 2));
}
#[test]
fn reference_rectangles() {
    let mut b = Buffer::new("a,b,c\nd,e,f");
    let mut t = Table::build(&b, ',').unwrap();
    t.anchor = Some(Cell::default());
    t.current = Cell::new(1, 1);
    assert_eq!(t.copy(&b).unwrap(), "a,b\nd,e");
    assert!(t.paste(&mut b, "A,B,C").is_err());
    assert_eq!(b.text(), "a,b,c\nd,e,f");
    t.paste(&mut b, "X").unwrap();
    assert_eq!(b.text(), "X,X,c\nX,X,f");
    t.anchor = Some(Cell::default());
    t.paste(&mut b, "P,Q\nR,S").unwrap();
    assert_eq!(b.text(), "P,Q,c\nR,S,f");
}
#[test]
fn sparse_rectangles_count_virtual_cells_before_copy_or_cut() {
    let source = format!("{}\n{}", ",".repeat(4095), "x\n".repeat(3000));
    let mut e = editor("sparse.csv", &source);
    e.clipboard = "keep this".into();
    keys(&mut e, "Z\r\x1a\x01");
    let before = e.doc().history_depths();
    assert_eq!(before, (0, 1));
    for action in ['c', 'x'] {
        assert!(e.update(Key::Ctrl(action)).is_empty());
        assert!(e.status.contains("table limits"));
        assert_eq!(e.clipboard, "keep this");
        assert_eq!(e.doc().buffer.text(), source);
        assert_eq!(e.doc().history_depths(), before);
        assert_eq!(
            e.doc().table.as_ref().unwrap().anchor,
            Some(Cell::default())
        );
        assert!(!e.doc().modified());
    }
}

#[test]
fn ragged_copy_encodes_missing_fields_and_keeps_old_clipboard_if_cut_fails() {
    let mut e = editor("ends.csv", "x,a,b,c\nx\nx,y,z\nx,\"unfinished");
    keys(&mut e, "\x1b[C\x1b[1;6F\x03");
    assert_eq!(e.clipboard, "a,b,c\n,,\ny,z,\nunfinished,,");
    let original = e.clipboard.clone();
    e.update(Key::Esc);
    assert!(e.update(Key::Ctrl('x')).is_empty());
    assert!(e.status.contains("unterminated"));
    assert_eq!(e.clipboard, original);
    assert_eq!(e.doc().history_depths(), (0, 0));
    assert!(!e.doc().modified());
}

#[test]
fn table_live_edit_cancel_and_save() {
    let mut e = editor("a.csv", "name,age\nAlex,20");
    keys(&mut e, "\x1b[BJane");
    assert_eq!(e.doc().buffer.text(), "name,age\nJane,20");
    let mut bytes = Vec::new();
    cmedit_rs::file::encode(e.doc(), &mut bytes).unwrap();
    assert_eq!(bytes, b"name,age\nJane,20\n");
    e.update(Key::Esc);
    assert_eq!(e.doc().buffer.text(), "name,age\nAlex,20");
    assert!(!e.doc().modified());
    keys(&mut e, "new\x1b[13;2utext\r\x1a");
    assert_eq!(e.doc().buffer.text(), "name,age\nAlex,20");
    keys(&mut e, "\x19\x1bt");
    assert!(e.doc().table.is_none());
    assert_eq!(e.doc().buffer.text(), "name,age\n\"new\ntext\",20");
    keys(&mut e, "\x1bt");
    assert_eq!(e.doc().table.as_ref().unwrap().height(1), 2)
}
#[test]
fn numeric_sort_header_and_undo() {
    let mut e = editor("price.tsv", "name\tqty\nx\t10\ny\t2\nz\t");
    keys(&mut e, "\x1b[C\x1bs");
    assert_eq!(e.doc().buffer.text(), "name\tqty\ny\t2\nx\t10\nz\t");
    keys(&mut e, "\x1a");
    assert_eq!(e.doc().buffer.text(), "name\tqty\nx\t10\ny\t2\nz\t");
    assert!(!e.doc().modified());
}

#[test]
fn caches_match_independent_rebuild_across_mixed_edits() {
    let mut e = editor("a.csv", "a,b,c\n1,2,3\n4,5,6\n7,8,9");
    let mut seed = 89u64;
    let ops = [
        "\x1b[C",
        "\x1b[D",
        "\x1b[A",
        "\x1b[B",
        "\t",
        "\x1b[Z",
        "X\r",
        "abc\x1b[13;2uZ\t",
        "你好\r",
        "\x1a",
        "\x19",
        "\x1b[3~",
        "\x1b[1;3B",
        "\x1b[3;5~",
        "\x1b[1;4C",
        "\x1b\x7f",
        "\x1bs",
        "\x1b[200~X,Y\nZ,W\x1b[201~",
    ];
    for i in 0..1800 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let op = ops[(seed >> 32) as usize % ops.len()];
        keys(&mut e, op);
        let d = e.doc();
        let t = d.table.as_ref().unwrap();
        let reference = Table::build(&d.buffer, ',').unwrap();
        assert_eq!(t.widths, reference.widths, "step {i} key {op:?}");
        assert_eq!(t.rows(), reference.rows());
        for row in 0..t.rows() {
            assert_eq!(t.first_line(row), reference.first_line(row));
            assert_eq!(t.line_count(row), reference.line_count(row));
            assert_eq!(t.row_len(row), reference.row_len(row));
        }
        assert_eq!(t.text_position(&d.buffer), d.cursor, "step {i}");
    }
}

#[test]
fn undo_restores_virtual_column_in_ragged_record() {
    let mut e = editor("a.csv", "one,two,three,four\na,b");
    keys(&mut e, "\x1b[1;5F");
    keys(&mut e, "填\r\x1a");
    let d = e.doc();
    let t = d.table.as_ref().unwrap();
    assert_eq!(t.current, Cell::new(1, 3));
    assert_eq!(d.cursor, Pos::new(1, 3));
    assert_eq!(d.buffer.text(), "one,two,three,four\na,b");
}

#[test]
fn row_splices_keep_multiline_records_and_heights_in_step() {
    let source = "a,b\n1,\"multi\nline\"\n2,second\n3,\"tail\ncontinued\"";
    let mut e = editor("x.csv", source);
    e.doc_mut()
        .table
        .as_mut()
        .unwrap()
        .user_heights
        .insert(2, 4);
    keys(&mut e, "\x1b[B\x1b[3;5~");
    assert_eq!(
        e.doc().buffer.text(),
        "a,b\n2,second\n3,\"tail\ncontinued\""
    );
    assert_eq!(
        e.doc().table.as_ref().unwrap().user_heights.get(&1),
        Some(&4)
    );
    for _ in 0..10 {
        keys(&mut e, "\x1a");
        assert_eq!(e.doc().buffer.text(), source);
        let t = e.doc().table.as_ref().unwrap();
        assert_eq!(t.first_line(3), 4);
        assert_eq!(t.value(&e.doc().buffer, Cell::new(1, 1)), "multi\nline");
        assert_eq!(t.user_heights.get(&2), Some(&4));
        keys(&mut e, "\x19");
        let t = e.doc().table.as_ref().unwrap();
        assert_eq!(t.first_line(2), 2);
        assert_eq!(t.first_line(3), 4);
    }
    keys(&mut e, "\x1a\x1b[1;5F");
    for _ in 0..150 {
        keys(&mut e, "\x1b[1;3B");
    }
    for _ in 0..150 {
        keys(&mut e, "\x1a");
    }
    assert_eq!(e.doc().buffer.text(), source);
    let t = e.doc().table.as_ref().unwrap();
    assert_eq!(t.first_line(t.rows()), 6);
}
#[test]
fn carriage_returns_are_normalized_before_csv_indexing() {
    let mut b = Buffer::new("a,b\nc,d");
    let mut t = Table::build(&b, ',').unwrap();
    t.set(&mut b, Cell::default(), "x\ry\r\nz").unwrap();
    assert_eq!(t.value(&b, Cell::default()), "x\ny\nz");
    assert_eq!(t.value(&b, Cell::new(0, 1)), "b");
    assert_eq!(t.first_line(1), 3);
    t.paste(&mut b, "foo,bar\r\nbaz,test\r\n").unwrap();
    assert_eq!(b.text(), "foo,bar\nbaz,test");
    assert_eq!(t.rows(), 2);
}
#[test]
fn unclosed_last_field_cannot_swallow_an_inserted_record() {
    let mut b = Buffer::new("a,b\nc,\"unfinished");
    let mut t = Table::build(&b, ',').unwrap();
    t.current = Cell::new(1, 1);
    assert!(t.structure(&mut b, Structure::Row(true)).is_err());
    assert_eq!(b.text(), "a,b\nc,\"unfinished");
    t.set(&mut b, t.current, "complete").unwrap();
    t.structure(&mut b, Structure::Row(true)).unwrap();
    assert_eq!(b.text(), "a,b\nc,complete\n,");
}

#[test]
fn sorting_or_extending_cannot_hide_cells_in_an_unclosed_field() {
    let source = "key,b,c\nz,2,3\n\"a";
    let mut b = Buffer::new(source);
    let mut t = Table::build(&b, ',').unwrap();
    t.current = Cell::new(2, 1);
    t.top = 2;
    let before = t.widths.clone();
    for op in [Structure::Col(true), Structure::Col(false)] {
        assert!(t.structure(&mut b, op).is_err());
    }
    for clip in ["new,next", "new\nnext"] {
        assert!(t.paste(&mut b, clip).is_err());
    }
    t.current = Cell::new(2, 0);
    assert!(t.sort(&mut b, true).is_err());
    assert_eq!(t.widths, before);
    assert_eq!(t.top, 2);
    assert_eq!(b.text(), source);
    // Explicitly writing the field is safe, even if its value is unchanged.
    t.paste(&mut b, "a,b,c\nx,y,z").unwrap();
    assert_eq!(b.text(), "key,b,c\nz,2,3\na,b,c\nx,y,z");
    assert_eq!((t.rows(), t.cols()), (4, 3));
}

#[test]
fn unclosed_fields_allow_operations_that_keep_them_last() {
    let mut b = Buffer::new("a,b,c\nz,y,\"t");
    let mut t = Table::build(&b, ',').unwrap();
    t.current = Cell::new(1, 0);
    t.structure(&mut b, Structure::Col(true)).unwrap();
    assert_eq!(b.text(), "a,,b,c\nz,,y,\"t");
    t.current = Cell::new(1, 0);
    t.paste(&mut b, "X,Y").unwrap();
    assert_eq!(b.text(), "a,,b,c\nX,Y,y,\"t");
    t.sort(&mut b, true).unwrap();
    assert_eq!(t.value(&b, Cell::new(1, 3)), "t");
}

#[test]
fn stray_suffixes_after_quotes_use_reference_order() {
    for (src, want) in [
        (r#""stray"tail"#, "straytail"),
        (r#""a"""x"#, "a\"x"),
        (r#""a"""#, "a\""),
        (r#""a"x""z"#, "ax\"\"z"),
    ] {
        let b = Buffer::new(src);
        let t = Table::build(&b, ',').unwrap();
        assert_eq!(t.value(&b, Cell::default()), want);
        assert_eq!(t.widths[0], want.len().max(3));
    }
}

#[test]
fn sorting_a_single_row_leaves_the_cell_edit_cancellable() {
    let mut e = editor("only.csv", "\"unchanged\",b");
    keys(&mut e, "hello\x1bs");
    assert_eq!(e.status, "Nothing to sort");
    assert!(e.doc().table.as_ref().unwrap().edit.is_some());
    assert_eq!(e.doc().history_depths(), (0, 0));
    e.update(Key::Esc);
    assert_eq!(e.doc().buffer.text(), "\"unchanged\",b");
    assert!(!e.doc().modified());
}

#[test]
fn typed_column_order_and_blank_tail_survive_both_directions() {
    for (values, asc) in [
        ("1,000\t500\t2,500\t50", "50\t500\t1,000\t2,500"),
        (
            "$100\t$1,000\t\t$50\t($4.50)\t£0",
            "($4.50)\t£0\t$50\t$100\t$1,000\t",
        ),
        ("50%\t5%\t12.5%", "5%\t12.5%\t50%"),
        (".5\t1\tB\t10", "1\t10\t.5\tB"),
        (
            "1.\t+8\t0X10\t(3)\t- 2\t0o11\t1e2\tB",
            "- 2\t(3)\t0o11\t0X10\t1e2\t+8\t1.\tB",
        ),
        ("+30\t+2\t-1\t+0.4", "-1\t+0.4\t+2\t+30"),
        (
            "ﬂower\tgolf\tſea\ttrail\tƏcho\tAlpha",
            "Alpha\tﬂower\tgolf\tſea\ttrail\tƏcho",
        ),
        (
            "15/01/2024\t01/12/2023\t01/02/2024",
            "01/12/2023\t15/01/2024\t01/02/2024",
        ),
        (
            "01/13/2024\t12/01/2023\t02/01/2024",
            "12/01/2023\t01/13/2024\t02/01/2024",
        ),
        ("1.1.69\t2.2.70\t1.5.00", "2.2.70\t1.5.00\t1.1.69"),
        (
            "2:30 PM\t9:00 AM\t11:59 PM\t12:00 am\t12:00 PM",
            "12:00 am\t9:00 AM\t12:00 PM\t2:30 PM\t11:59 PM",
        ),
        (
            "2024-02-29 11:31\t2024-02-29T9:01:59Z\t2024-01-15T23:59:34",
            "2024-01-15T23:59:34\t2024-02-29T9:01:59Z\t2024-02-29 11:31",
        ),
        (
            "31/01/2024\t12/02/2025\t29/02/2023",
            "12/02/2025\t29/02/2023\t31/01/2024",
        ),
        (
            "not a date\t2024-02-01\t2024-01-15",
            "2024-01-15\t2024-02-01\tnot a date",
        ),
        ("9,999\t12,345\t1,23", "1,23\t12,345\t9,999"),
    ] {
        let raw = format!("value\n{}", values.replace('\t', "\n"));
        let mut e = editor("order.tsv", &raw);
        e.update(Key::Alt('s'));
        assert_eq!(
            e.doc().buffer.text(),
            format!("value\n{}", asc.replace('\t', "\n")),
            "{values}"
        );
        e.update(Key::Alt('s'));
        let mut desc = asc
            .split('\t')
            .filter(|s| !s.is_empty())
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        if asc.ends_with('\t') {
            desc.push('\n');
        }
        assert_eq!(e.doc().buffer.text(), format!("value\n{desc}"));
        keys(&mut e, "\x1a\x1a");
        assert_eq!(e.doc().buffer.text(), raw);
    }
}

#[test]
fn sort_and_structure_move_sparse_size_overrides() {
    let mut e = editor("prices.csv", "amount,name\n$10,A\n$2,B\n$10,C\n,D");
    let t = e.doc_mut().table.as_mut().unwrap();
    t.user_heights.insert(1, 5);
    t.user_widths.insert(1, 12);
    t.current.row = 1;
    e.update(Key::Alt('s'));
    assert_eq!(e.doc().buffer.text(), "amount,name\n$2,B\n$10,A\n$10,C\n,D");
    let t = e.doc().table.as_ref().unwrap();
    assert_eq!(t.current.row, 2);
    assert_eq!(t.user_heights.get(&2), Some(&5));
    assert_eq!(t.width(1), 12);
    e.update(Key::Alt('s'));
    assert_eq!(e.doc().buffer.text(), "amount,name\n$10,A\n$10,C\n$2,B\n,D");
    keys(&mut e, "\x1b[1;4C");
    assert_eq!(e.doc().table.as_ref().unwrap().width(2), 12);
    e.update(Key::Alt('\x7f'));
    assert_eq!(e.doc().table.as_ref().unwrap().width(1), 12);
}

#[test]
fn abandoned_edit_and_rejected_paste_do_not_consume_history() {
    let mut e = editor("history.csv", "a,b\n1,2");
    keys(&mut e, "Q\r\x1a");
    assert_eq!(e.doc().history_depths(), (0, 1));
    keys(&mut e, "X");
    assert_eq!(e.doc().history_depths(), (0, 1));
    assert_eq!(e.doc().buffer.text(), "a,b\nX,2");
    e.update(Key::Esc);
    assert!(!e.doc().modified());
    keys(&mut e, "\x1b[1;2C");
    e.update(Key::Paste("1,2,3".into()));
    assert!(e.status.contains("shape"));
    assert_eq!(e.doc().history_depths(), (0, 1));
    e.update(Key::Ctrl('y'));
    assert_eq!(e.doc().buffer.text(), "Q,b\n1,2");
    assert_eq!(e.doc().table.as_ref().unwrap().current, Cell::new(1, 1));
    assert!(e.doc().table.as_ref().unwrap().anchor.is_none());
}

#[test]
fn rectangular_paste_preserves_the_selection_and_missing_clipboard_fields() {
    let mut e = editor("clip.csv", "\"a\",b\nx,y");
    keys(&mut e, "\x1b[1;2C\x1b[1;2B\x03");
    assert_eq!(e.clipboard, "a,b\nx,y");
    e.update(Key::Paste("1,2\n3".into()));
    assert_eq!(e.doc().buffer.text(), "1,2\n3,y");
    assert_eq!(
        e.doc().table.as_ref().unwrap().anchor,
        Some(Cell::default())
    );
    e.update(Key::Ctrl('x'));
    assert_eq!(e.clipboard, "1,2\n3,y");
    assert_eq!(e.doc().buffer.text(), ",\n,");
    keys(&mut e, "\x1a\x1a");
    assert!(!e.doc().modified());
    assert_eq!(e.doc().buffer.text(), "\"a\",b\nx,y");
}

#[test]
fn returning_to_the_saved_grid_restores_optional_quotes_and_history() {
    let initial = "\"🙂\",\"\",b,\"1,2\",\"a\"\"b\"\n\"one\ntwo\",\"α\",c";
    let mut e = editor("quotes.csv", initial);
    keys(&mut e, "x\tλ\t");
    assert!(e.doc().modified());
    keys(&mut e, "\x1b[H🙂\t\x1b[3~");
    assert_eq!(e.doc().buffer.text(), initial);
    assert!(!e.doc().modified());
    keys(&mut e, "\x1a");
    assert!(e.doc().modified());
    keys(&mut e, "\x19");
    assert_eq!(e.doc().buffer.text(), initial);
    assert!(!e.doc().modified());
    e.doc_mut().format.bom = true;
    assert!(e.doc().modified());
    let mut encoded = vec![];
    cmedit_rs::file::encode(e.doc(), &mut encoded).unwrap();
    assert_eq!(encoded, format!("\u{feff}{initial}\n").as_bytes());
}

#[test]
fn cycling_views_keeps_quotes_but_respects_deliberate_source_edits() {
    let mut e = editor("toggle.csv", "\"a\",b");
    keys(&mut e, "Z\x1bt\x1bta\r");
    assert_eq!(e.doc().buffer.text(), "\"a\",b");
    assert!(!e.doc().modified());
    keys(&mut e, "\x1bt\x1b[H\x1b[3~\x1b[C\x1b[3~\x1b[H\x1bt");
    assert_eq!(e.doc().buffer.text(), "a,b");
    keys(&mut e, "Z\ra\r");
    assert_eq!(e.doc().buffer.text(), "a,b");
    assert!(e.doc().modified());
}

#[test]
fn saved_quote_positions_are_independent_of_live_line_counts_and_row_sizes() {
    let initial = "\"a\",\"one\ntwo\"\n\"b\",,\"c\"\n\"d\"\n\"e\",end";
    let mut b = Buffer::new(initial);
    let mut t = Table::build(&b, ',').unwrap();
    for (row, col, val) in [
        (0, 1, "long\nnew\nrow"),
        (2, 0, "short"),
        (3, 0, "z"),
        (2, 0, "d"),
        (3, 0, "e"),
        (0, 1, "one\ntwo"),
    ] {
        t.set(&mut b, Cell::new(row, col), val).unwrap();
    }
    assert_eq!(b.text(), initial);
    t.current = Cell::new(1, 0);
    t.paste(&mut b, "x,y,z\nw").unwrap();
    assert_ne!(b.text(), initial);
    t.paste(&mut b, "b,,c\nd").unwrap();
    assert_eq!(b.text(), initial);
    t.set(&mut b, Cell::new(2, 1), "").unwrap();
    assert_eq!(t.row_len(2), 2);
    assert_eq!(t.row_text(&b, 2), "\"d\",");
    t.set(&mut b, Cell::new(0, 1), "one").unwrap();
    assert_eq!(t.first_line(1), 1);
    assert_eq!(t.value(&b, Cell::new(0, 1)), "one");
}

#[test]
fn failed_save_all_cancels_quit_and_respects_new_dialogs() {
    use cmedit_rs::{dialog::Kind, editor::Effect};
    for concurrent in [false, true] {
        let mut e = editor("saving.csv", "a,b");
        keys(&mut e, "X\r");
        let Effect::Batch(tasks) = e.save_all(true).pop().unwrap() else {
            panic!()
        };
        if concurrent {
            e.dialog = Some(cmedit_rs::dialog::Dialog::new(
                Kind::GoTo,
                "Go To",
                "",
                &["Go"],
            ));
        }
        let errors = tasks
            .into_iter()
            .map(|t| (t, Err("disk full".into())))
            .collect();
        assert!(e.batch_done(errors).is_empty());
        assert!(e.saving.is_none() && e.doc().modified());
        assert!(e.status.contains("saving.csv: disk full"));
        let d = e.dialog.as_ref().unwrap();
        if concurrent {
            assert_eq!(d.kind, Kind::GoTo);
        } else {
            assert_eq!(d.kind, Kind::Message);
            assert!(d.message.contains("saving.csv: disk full"));
            assert!(e.update(Key::Enter).is_empty());
            assert!(e.dialog.is_none() && e.doc().modified());
        }
    }
}

#[test]
fn asynchronous_save_uses_the_quotes_and_multiline_rows_of_its_snapshot() {
    use cmedit_rs::{document::Stamp, editor::Effect};
    let mut e = editor("saving.tsv", "\"1\n2\"\ts\n\"A\"\t\"B\"");
    keys(&mut e, "T\x1b[13;2uV\x1b[13;2uZ\r");
    let saved = e.doc().buffer.text().into_owned();
    let Effect::Batch(tasks) = e.save_all(false).pop().unwrap() else {
        panic!()
    };
    keys(&mut e, "X\r\x1b[1;5HQ\r");
    let stamp = Stamp {
        modified: std::time::SystemTime::UNIX_EPOCH,
        len: saved.len() as u64 + 1,
    };
    e.batch_done(tasks.into_iter().map(|t| (t, Ok(stamp))).collect());
    assert!(e.doc().modified());
    assert_eq!(e.doc().buffer.text(), "Q\ts\nX\t\"B\"");
    keys(&mut e, "A\r\x1b[1;5HT\x1b[13;2uV\x1b[13;2uZ\r");
    assert_eq!(e.doc().buffer.text(), saved);
    assert!(!e.doc().modified());
    keys(&mut e, "D\r");
    e.doc_mut().mark_saved();
    keys(&mut e, "A\r");
    assert_eq!(e.doc().buffer.text(), "\"T\nV\nZ\"\ts\nA\t\"B\"");
    assert!(e.doc().modified());
    keys(&mut e, "D\r");
    assert!(!e.doc().modified());
}

#[test]
fn quotes_are_never_restored_by_ignoring_delimiters_or_unterminated_fields() {
    for (original, changed, expected) in [
        ("\"ab\",c", "a", "a,c"),
        ("\"ab\",c", "cd", "cd,c"),
        ("\"a,b\",c", "a", "a,c"),
        ("\"a\",\"open", "a", "a,\"open"),
        ("\"a\",\"b\"", "\"a\"", "\"\"\"a\"\"\",\"b\""),
    ] {
        let mut b = Buffer::new(original);
        let mut t = Table::build(&b, ',').unwrap();
        t.set(&mut b, Cell::default(), "different").unwrap();
        t.set(&mut b, Cell::default(), changed).unwrap();
        assert_eq!(b.text(), expected, "{original:?}");
    }
}

#[test]
fn editing_either_side_of_a_long_record_preserves_unicode_positions_and_undo() {
    let left = "尾🙂,";
    let field = "ø界\"\"".repeat(4097);
    let source = format!("id,data,notes\n{left}\"{field}\n\"\"second\",tail\n2,y,z");
    let mut e = editor("long.csv", &source);
    keys(&mut e, "\x1b[B\x1b[F");
    assert_eq!(e.doc().cursor, Pos::new(2, 10));
    keys(&mut e, "more\x1b[13;2uagain\t");
    assert_eq!(e.doc().cursor, Pos::start(4));
    keys(&mut e, "\x1b[A\x1b[Habc\t");
    assert_eq!(e.doc().cursor, Pos::new(1, 4));
    let edited = e.doc().buffer.text().into_owned();
    assert_eq!(
        edited,
        source
            .replacen(left, "abc,", 1)
            .replace("tail", "\"more\nagain\"")
    );
    for _ in 0..4 {
        keys(&mut e, "\x1a\x1a");
        assert_eq!(e.doc().buffer.text(), source);
        assert!(!e.doc().modified());
        keys(&mut e, "\x19\x19");
        assert_eq!(e.doc().buffer.text(), edited);
        assert_eq!(e.doc().table.as_ref().unwrap().first_line(2), 4);
    }
    keys(&mut e, "\x1b[Fnew");
    e.update(Key::Esc);
    assert_eq!(e.doc().buffer.text(), edited);
    let d = e.doc_mut();
    d.goto_text(Pos::new(2, 3));
    assert_eq!(d.table.as_ref().unwrap().current, Cell::new(1, 1));
    assert_eq!(d.cursor, Pos::new(1, 4));
}

#[test]
fn cancelling_a_virtual_cell_preserves_exact_source_and_no_redo_side_effects() {
    let mut e = editor("short.csv", "long,header,spans\n\"one\"");
    keys(&mut e, "\x1b[B\x1b[Fz");
    assert_eq!(e.doc().buffer.text(), "long,header,spans\n\"one\",,z");
    e.update(Key::Esc);
    assert_eq!(e.doc().buffer.text(), "long,header,spans\n\"one\"");
    assert_eq!(e.doc().history_depths(), (0, 0));
    assert!(!e.doc().modified());
    keys(&mut e, "z\x7f\r");
    assert_eq!(e.doc().table.as_ref().unwrap().row_len(1), 1);
    assert!(!e.doc().modified());
}

#[test]
fn switching_or_toggling_keeps_the_live_edit_as_a_single_step() {
    let mut e = editor("active.csv", "x,y\n1,2");
    keys(&mut e, "hello\x0e\x1b1");
    assert_eq!(e.doc().history_depths(), (1, 0));
    assert!(e.doc().table.as_ref().unwrap().edit.is_none());
    e.update(Key::Ctrl('z'));
    assert_eq!(e.doc().buffer.text(), "x,y\n1,2");
    keys(&mut e, "again\x1bt\x1bt\x1a");
    assert_eq!(e.doc().buffer.text(), "x,y\n1,2");
}

#[test]
fn find_counts_decoded_cells_and_marks_each_hit_once() {
    use cmedit_rs::render::{Screen, Style, draw};
    let mut e = editor(
        "cities.csv",
        "name,city,notes\nAlice,Paris,\"Paris Paris\"\nBob,Rome,\"ab,cd\"\nCarol,Paris,blue",
    );
    let lit = |e: &Editor| {
        let mut s = Screen::default();
        draw(e, &mut s);
        s.cells.iter().filter(|c| c.style == Style::Find).count()
    };
    assert_eq!(lit(&e), 0);
    keys(&mut e, "\x06Paris");
    assert_eq!(e.dialog.as_ref().unwrap().note, "3 matching cells");
    assert!(lit(&e) >= 5 + 11 + 5);
    e.update(Key::Enter);
    assert_eq!(e.status, "Match 1 of 3 in B2");
    assert_eq!(lit(&e), 0);
    for (key, msg) in [
        ("\x1bOR", "Match 2 of 3 in C2"),
        ("\x1bOR", "Match 3 of 3 in B4"),
        ("\x1bOR", "Match 1 of 3 in B2"),
        ("\x1b[1;2R", "Match 3 of 3 in B4"),
    ] {
        keys(&mut e, key);
        assert_eq!(e.status, msg);
    }
    keys(&mut e, "\x06,");
    assert_eq!(e.dialog.as_ref().unwrap().note, "1 matching cell");
    e.update(Key::Enter);
    assert_eq!(e.status, "Match 1 of 1 in C3");
    keys(&mut e, "\x06\"");
    assert_eq!(e.dialog.as_ref().unwrap().note, "No matches");
    assert_eq!(lit(&e), 0);
}

#[test]
fn find_in_sparse_tables_skips_the_live_scan_but_keeps_visible_matches() {
    use cmedit_rs::render::{Screen, Style, draw};
    let s = format!("head{}x\nneedle\n{}", ",".repeat(100), "row\n".repeat(201));
    let mut e = editor("sparse.csv", &s);
    keys(&mut e, "\x06needle");
    assert!(e.dialog.as_ref().unwrap().note.is_empty());
    let mut screen = Screen::default();
    draw(&e, &mut screen);
    assert!(screen.cells.iter().any(|c| c.style == Style::Find));
    e.update(Key::Enter);
    assert_eq!(e.status, "Found in A2");
    keys(&mut e, "\x1b[1;2R");
    assert_eq!(e.status, "Found in A2");
}

#[test]
fn find_count_is_capped_but_cell_search_continues() {
    let mut e = editor("big.csv", &"match\n".repeat(1002));
    keys(&mut e, "\x06match");
    assert_eq!(e.dialog.as_ref().unwrap().note, "1000+ cells");
    e.update(Key::Enter);
    assert_eq!(e.status, "Found in A1");
    keys(&mut e, "\x1b[1;2R");
    assert_eq!(e.status, "Found in A1002");
}

fn size_mouse(x: usize, y: usize, pressed: bool, drag: bool, clicks: u8) -> Key {
    use cmedit_rs::input::{Button, Mouse};
    Key::Mouse(Mouse {
        x,
        y,
        pressed,
        drag,
        clicks,
        button: Button::Left,
        mods: Default::default(),
    })
}

#[test]
fn horizontal_panning_uses_display_widths_and_keeps_an_unclipped_cursor() {
    let b = Buffer::new("a,bb,ccc\ndddd,e,f");
    let mut t = Table::build(&b, ',').unwrap();
    t.user_widths.insert(1, 20);
    for x in 0..34 {
        t.pan_to(x);
        let expected = match x {
            0..5 => (0, x),
            5..26 => (1, x - 5),
            26..30 => (2, x - 26),
            _ => (2, 0),
        };
        assert_eq!((t.left, t.x_off), expected, "horizontal offset {x}");
        assert_eq!(t.horizontal_extent(), (30, if x < 30 { x } else { 26 }));
        let c = t.columns(18)[0];
        assert_eq!((c.col, c.skip, c.x), (expected.0, expected.1, t.gutter()));
    }
    t.user_widths.clear();
    t.current = Cell::new(1, 2);
    t.pan_to(8);
    t.ensure_visible(t.gutter() + 6, 5, false);
    assert_eq!((t.left, t.x_off), (1, 3));
    t.pan_to(5);
    t.ensure_visible(t.gutter() + 6, 5, false);
    assert_eq!((t.left, t.x_off), (2, 0));
}

#[test]
fn table_scrollbar_drags_capture_the_mouse_and_do_not_move_the_horizontal_cursor() {
    use cmedit_rs::render::{Screen, draw};
    let mut e = editor("wide.csv", "name,description,end\nx,y,z");
    e.resize(12, 40);
    let t = e.doc_mut().table.as_mut().unwrap();
    t.user_widths.insert(1, 120);
    let start = t.gutter();
    let l = e.layout();
    let y = l.top + l.view.height;
    let right = l.cols - 2;
    let mut s = Screen::default();
    draw(&e, &mut s);
    assert_eq!(s.cells[y * s.cols + start].ch, '█');
    assert_eq!(s.cells[y * s.cols + right].ch, '─');
    e.update(size_mouse(start + 2, y, true, false, 1));
    e.update(size_mouse(22, 0, true, true, 1));
    let t = e.doc().table.as_ref().unwrap();
    assert!(t.left == 1 && t.x_off > 0);
    assert_eq!(t.current, Cell::default());
    assert!(e.menu.is_none());
    e.update(size_mouse(right, 11, true, true, 1));
    e.update(size_mouse(right, 11, false, false, 1));
    let t = e.doc().table.as_ref().unwrap();
    let (total, off) = t.horizontal_extent();
    assert_eq!(off, total - (l.view.width - start));
    assert_eq!(t.current, Cell::default());
    draw(&e, &mut s);
    assert_eq!(s.cells[y * s.cols + right].ch, '█');
    assert!(s.cursor.is_none());
    e.update(size_mouse(start, y, true, true, 1));
    assert_eq!(e.doc().table.as_ref().unwrap().horizontal_extent().1, off);
    keys(&mut e, "\x1b[H");
    assert_eq!(e.doc().table.as_ref().unwrap().horizontal_extent().1, 0);
    assert!(!e.doc().modified());
}

#[test]
fn left_clipping_preserves_gutter_wide_heads_marks_separators_and_resize_handles() {
    use cmedit_rs::render::{Screen, draw};
    let mut e = editor("clip.csv", "界abc,second,third\n界\u{301}XY,x,y");
    let t = e.doc_mut().table.as_mut().unwrap();
    t.user_widths.insert(0, 5);
    t.pan_to(1);
    let g = t.gutter();
    let mut s = Screen::default();
    draw(&e, &mut s);
    let row = &s.cells[3 * s.cols..4 * s.cols];
    assert_eq!(row[g - 2].ch, '2');
    assert_eq!(row[g].ch, ' ');
    assert_eq!(
        row[g],
        row[g + 3],
        "a clipped mark must not attach to the next cell"
    );
    assert_eq!(row[g + 1].ch, 'X');
    assert_eq!(row[g + 2].ch, 'Y');
    assert_eq!(row[g + 4].ch, '│');
    e.update(size_mouse(g + 4, 1, true, false, 1));
    e.update(size_mouse(g + 10, 1, true, true, 1));
    assert_eq!(e.doc().table.as_ref().unwrap().width(0), 11);
    e.update(size_mouse(g + 10, 1, false, false, 1));
    let t = e.doc_mut().table.as_mut().unwrap();
    t.pan_to(11);
    draw(&e, &mut s);
    assert_eq!(s.cells[3 * s.cols + g].ch, '│');
    assert_eq!(s.cells[3 * s.cols + g + 1].ch, 'x');
    e.update(size_mouse(g + 1, 3, true, false, 1));
    assert_eq!(e.doc().table.as_ref().unwrap().current, Cell::new(1, 1));
}

#[test]
fn vertical_table_scrollbar_reaches_the_last_tall_row_and_keeps_the_header() {
    use cmedit_rs::render::{Screen, draw};
    let mut e = editor(
        "tall.csv",
        "frozen\n\"1\n2\n3\"\n\"4\n5\n6\"\n\"7\n8\n9\"\n\"10\n11\n12\"",
    );
    e.resize(12, 48);
    e.config.freeze = true;
    let l = e.layout();
    let mut s = Screen::default();
    draw(&e, &mut s);
    let x = l.cols - 1;
    let bottom = l.top + l.view.height - 1;
    assert_eq!(s.cells[l.top * s.cols + x].ch, '█');
    assert_eq!(s.cells[bottom * s.cols + x].ch, '│');
    e.update(size_mouse(x, bottom, true, false, 1));
    let t = e.doc().table.as_ref().unwrap();
    assert_eq!(t.top, 3);
    assert_eq!(t.current, Cell::new(3, 0));
    let rows = t.visible(l.view.height, true);
    assert_eq!(rows[0].row, 0);
    assert_eq!(rows.last().unwrap().row, 4);
    e.update(size_mouse(1, 0, true, true, 1));
    e.update(size_mouse(1, 0, false, false, 1));
    assert_eq!(e.doc().table.as_ref().unwrap().top, 1);
    assert!(e.menu.is_none());
    assert!(!e.doc().modified());
}

#[test]
fn tall_row_drag_double_click_and_clamping_share_screen_geometry() {
    use cmedit_rs::render::{Renderer, Screen, draw};
    let mut e = editor("tall.csv", "a,b\nx,\"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\"\ny,z");
    let marker = |e: &Editor, y: usize| {
        let mut s = Screen::default();
        draw(e, &mut s);
        s.cells[y * s.cols + 1].ch
    };
    assert_eq!(marker(&e, 5), '+');
    let mut r = Renderer::default();
    e.update(size_mouse(2, 5, true, false, 1));
    assert!(r.frame(&e).contains("]22;row-resize"));
    e.update(size_mouse(1, 7, true, true, 1));
    assert_eq!(e.doc().table.as_ref().unwrap().height(1), 5);
    assert!(e.status.contains("5 of 10"));
    e.update(size_mouse(1, 23, false, false, 1)); // release beyond data region
    assert_eq!(marker(&e, 7), '+');
    e.update(size_mouse(1, 7, true, false, 2));
    assert_eq!(e.doc().table.as_ref().unwrap().height(1), 3);
    e.update(size_mouse(1, 5, true, false, 2));
    assert_eq!(e.doc().table.as_ref().unwrap().height(1), 10);
    assert_eq!(marker(&e, 12), '−');
    e.update(size_mouse(1, 12, true, false, 1));
    e.update(size_mouse(1, 1, true, true, 1));
    e.update(size_mouse(1, 0, false, false, 1));
    assert_eq!(e.doc().table.as_ref().unwrap().height(1), 3);
    assert!(e.doc().table.as_ref().unwrap().user_heights.is_empty());
    assert!(!e.doc().modified());
}

#[test]
fn resize_handles_ignore_cell_hover_and_survive_narrowing_the_view() {
    use cmedit_rs::{
        input::{Button, Mouse},
        render::Renderer,
    };
    let mut e = editor("t.csv", "abcd,b\nc,d");
    let mut r = Renderer::default();
    e.update(Key::Char('x'));
    e.update(Key::Mouse(Mouse {
        x: 3,
        y: 2,
        button: Button::None,
        pressed: true,
        drag: false,
        clicks: 0,
        mods: Default::default(),
    }));
    assert!(e.doc().table.as_ref().unwrap().edit.is_some());
    e.update(Key::Esc);
    e.update(size_mouse(7, 1, true, false, 1));
    assert!(r.frame(&e).contains("]22;col-resize"));
    e.update(size_mouse(53, 3, true, true, 1));
    assert_eq!(e.doc().table.as_ref().unwrap().width(0), 50);
    e.resize(10, 18);
    e.update(size_mouse(1, 1, true, true, 1));
    e.update(size_mouse(1, 9, false, false, 1));
    assert_eq!(e.doc().table.as_ref().unwrap().width(0), 2);
    e.update(size_mouse(5, 1, true, false, 2));
    assert_eq!(e.doc().table.as_ref().unwrap().width(0), 4);
    assert_eq!(e.doc().table.as_ref().unwrap().height(0), 1);
    assert_eq!(e.doc().history_depths(), (0, 0));
}
