//! Compare logical ragged rows, fields, column widths and row heights.
use cmedit_rs::{
    buffer::Buffer,
    csv::{Cell, Table},
    document::Document,
    editor::{Editor, Effect},
    input::{Decoder, Key},
};
use std::io::{self, BufRead, Write};
fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    if std::env::args().nth(1).as_deref() == Some("--table") {
        return table(&mut out);
    }
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut chars = line
            .split_whitespace()
            .map(|s| char::from_u32(s.parse().unwrap()).unwrap());
        let sep = chars.next().unwrap();
        let (b, _) = Buffer::from_file(&chars.collect::<String>());
        let t = Table::build(&b, sep).unwrap();
        grid(&mut out, &t, &b)?;
    }
    Ok(())
}

fn grid(out: &mut impl Write, t: &Table, b: &Buffer) -> io::Result<()> {
    for (i, w) in t.widths.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?
        }
        write!(out, "{w}")?;
    }
    for row in 0..t.rows() {
        write!(out, "|{}:", t.line_count(row))?;
        for col in 0..t.row_len(row) {
            if col > 0 {
                write!(out, ";")?
            }
            for (i, ch) in t.value(b, Cell::new(row, col)).chars().enumerate() {
                if i != 0 {
                    write!(out, ",")?
                }
                write!(out, "{}", ch as u32)?
            }
        }
    }
    writeln!(out)?;
    Ok(())
}

fn table(out: &mut impl Write) -> io::Result<()> {
    let fresh = || Editor::new(40, 120, Default::default());
    let mut e = fresh();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let text = |s: &str| {
            s.split_whitespace()
                .map(|n| char::from_u32(n.parse().unwrap()).unwrap())
                .collect::<String>()
        };
        let effects = if let Some(rest) = line.strip_prefix('@') {
            e = fresh();
            let mut d = Document::new(Buffer::new(&text(&rest[1..])), Default::default());
            d.path = Some(
                if rest.starts_with('t') {
                    "trace.tsv"
                } else {
                    "trace.csv"
                }
                .into(),
            );
            e.loaded(d);
            vec![]
        } else if let Some(rest) = line.strip_prefix('p') {
            e.update(Key::Paste(text(rest)))
        } else {
            let bytes = line
                .split_whitespace()
                .map(|s| s.parse::<u8>().unwrap())
                .collect::<Vec<_>>();
            let [key] = Decoder::default()
                .feed(&bytes, true)
                .try_into()
                .unwrap_or_else(|_| panic!("{bytes:?}"));
            e.update(key)
        };
        let d = e.doc();
        for b in d.buffer.text().as_bytes() {
            write!(out, "{b:02x}")?;
        }
        write!(out, "\t")?;
        let Some(t) = &d.table else {
            writeln!(out, "text")?;
            continue;
        };
        let (ay, ax) = t
            .anchor
            .map_or((-1, -1), |c| (c.row as isize, c.col as isize));
        let edit = t.edit.as_ref().map_or(-1, |v| v.field.cursor as isize);
        let (u, r) = d.history_depths();
        write!(
            out,
            "{} {} {ay} {ax} {edit} {} {u} {r}|",
            t.current.row,
            t.current.col,
            d.modified() as u8
        )?;
        if effects.contains(&Effect::Copy) {
            for (i, c) in e.clipboard.chars().enumerate() {
                if i != 0 {
                    write!(out, ",")?;
                }
                write!(out, "{}", c as u32)?;
            }
        } else {
            write!(out, "-")?;
        }
        write!(out, "|")?;
        grid(out, t, &d.buffer)?;
    }
    Ok(())
}
