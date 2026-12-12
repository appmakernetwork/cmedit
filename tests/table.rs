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
    assert_eq!(t.copy(&b), "a,b\nd,e");
    assert!(t.paste(&mut b, "A,B,C").is_err());
    assert_eq!(b.text(), "a,b,c\nd,e,f");
    t.paste(&mut b, "X").unwrap();
    assert_eq!(b.text(), "X,X,c\nX,X,f");
    t.anchor = Some(Cell::default());
    t.paste(&mut b, "P,Q\nR,S").unwrap();
    assert_eq!(b.text(), "P,Q,c\nR,S,f");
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
