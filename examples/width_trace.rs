//! Binary scalar properties or numeric string geometry for the Haskell checks.
use cmedit_rs::{
    buffer::{Buffer, Pos},
    width,
};
use std::io::{self, BufRead, Write};

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    if std::env::args().nth(1).as_deref() == Some("scalars") {
        for c in '\0'..=char::MAX {
            out.write_all(&[
                width::char_width(c) as u8,
                width::combining(c) as u8,
                width::invisible(c) as u8,
                width::glyph(0, c) as u8,
                width::glyph(1, c) as u8,
                width::ui_width(0, c) as u8,
                width::ui_width(1, c) as u8,
                width::advance(4, 1, c) as u8,
            ])?;
        }
    } else {
        for wire in io::stdin().lock().lines() {
            let wire = wire?;
            let mut fields = wire
                .split_ascii_whitespace()
                .map(|n| n.parse::<usize>().unwrap());
            let [tab, width, cur, target] = std::array::from_fn(|_| fields.next().unwrap());
            let text = fields
                .map(|n| char::from_u32(n as u32).unwrap())
                .collect::<String>();
            let (off, pos) = width::input_window(&text, cur, width);
            let display = width::display(&text, cur, tab);
            let column = width::column(&text, target, tab);
            let buffer = Buffer::new(&text);
            assert_eq!(buffer.display(Pos::new(0, cur), tab), display);
            assert_eq!(buffer.column(0, target, tab), column);
            write!(
                out,
                "{} {} {} {off} {pos} {display} {column}",
                width::cells(&text),
                width::take_cells(&text, width).chars().count(),
                width::suffix(&text, width).chars().count()
            )?;
            for (_, end) in width::wrap(&text, width, tab) {
                write!(out, " {end}")?;
            }
            writeln!(out)?;
        }
    }
    out.flush()
}
