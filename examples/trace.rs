//! Same byte/event and state wire format as tools/Oracle.hs.
use cmedit_rs::{editor::Editor, input::Decoder};
use std::io::{self, BufRead, Write};

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let initial = || Editor::new(40, 120, Default::default());
    let mut e = initial();
    let mut decoder = Decoder::default();
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.is_empty() {
            e = initial();
            continue;
        }
        let bytes = line
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect::<Vec<u8>>();
        let keys = decoder.feed(&bytes, true);
        assert_eq!(keys.len(), 1, "{bytes:?}");
        for key in keys {
            e.update(key);
        }
        let doc = e.doc();
        let p = doc.cursor;
        let (l, c) = doc
            .anchor
            .filter(|&q| q != p)
            .map_or((-1, -1), |q| (q.line as isize, q.col as isize));
        let (u, r) = doc.history_depths();
        write!(
            out,
            "{} {} {l} {c} {} {} {u} {r} {}|",
            p.line,
            p.col,
            doc.modified() as u8,
            doc.overwrite as u8,
            doc.desired
        )?;
        for (i, ch) in doc.buffer.text().chars().enumerate() {
            if i > 0 {
                write!(out, ",")?
            }
            write!(out, "{}", ch as u32)?;
        }
        write!(out, "|")?;
        for (i, ch) in e.clipboard.chars().enumerate() {
            if i > 0 {
                write!(out, ",")?
            }
            write!(out, "{}", ch as u32)?;
        }
        writeln!(out)?;
    }
    Ok(())
}
