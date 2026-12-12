//! Read the same rows, columns and wire bytes as the Haskell VT oracle.
use cmedit_rs::vt::{Event, Vt, text};
use std::io::{self, BufRead, Write};
fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut args = line.split_whitespace();
        let mut v = Vt::new(
            args.next().unwrap().parse().unwrap(),
            args.next().unwrap().parse().unwrap(),
            100,
        );
        let bytes = args.map(|n| n.parse().unwrap()).collect::<Vec<u8>>();
        let replies: Vec<u8> = v
            .feed(&bytes)
            .into_iter()
            .filter_map(|e| {
                if let Event::Reply(b) = e {
                    Some(b)
                } else {
                    None
                }
            })
            .flatten()
            .collect();
        let (y, x) = v
            .cursor()
            .map_or((-1, -1), |(y, x)| (y as isize, x as isize));
        write!(
            out,
            "{y} {x} {} {} {} {} {} {} {}|",
            v.history_len(),
            v.first(),
            v.alternate() as u8,
            v.modes.paste as u8,
            v.modes.app_cursor as u8,
            v.modes.focus as u8,
            v.keyboard()
        )?;
        let screen = (0..v.rows())
            .map(|i| text(&v.view(0, i)))
            .collect::<Vec<_>>()
            .join("\n");
        let csv = |n: Vec<u32>| {
            n.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        writeln!(
            out,
            "{}|{}",
            csv(screen.chars().map(|c| c as u32).collect()),
            csv(replies.into_iter().map(u32::from).collect())
        )?;
    }
    Ok(())
}
