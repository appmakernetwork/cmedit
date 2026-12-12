//! Compare logical ragged rows, fields, column widths and row heights.
use cmedit_rs::{
    buffer::Buffer,
    csv::{Cell, Table},
};
use std::io::{self, BufRead, Write};
fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut chars = line
            .split_whitespace()
            .map(|s| char::from_u32(s.parse().unwrap()).unwrap());
        let sep = chars.next().unwrap();
        let (b, _) = Buffer::from_file(&chars.collect::<String>());
        let t = Table::build(&b, sep).unwrap();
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
                for (i, ch) in t.value(&b, Cell::new(row, col)).chars().enumerate() {
                    if i != 0 {
                        write!(out, ",")?
                    }
                    write!(out, "{}", ch as u32)?
                }
            }
        }
        writeln!(out)?;
    }
    Ok(())
}
