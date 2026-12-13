//! Read the same rows, columns and wire bytes as the Haskell VT oracle.
use cmedit_rs::vt::{Event, Vt, text};
use std::io::{self, BufRead, Write};
fn main() -> io::Result<()> {
    let pictures = std::env::args().nth(1).as_deref() == Some("--graphics");
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut args = line.split_whitespace();
        let mut v = Vt::new(
            args.next().unwrap().parse().unwrap(),
            args.next().unwrap().parse().unwrap(),
            100,
        );
        if pictures {
            v.set_host(Some((8, 16)), true);
        }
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
        write!(
            out,
            "{}|{}",
            csv(screen.chars().map(|c| c as u32).collect()),
            csv(replies.into_iter().map(u32::from).collect())
        )?;
        if pictures {
            for offset in [0, 5, 100] {
                write!(out, "|")?;
                for (i, l) in v.pictures(offset).iter().enumerate() {
                    let (p, img) = (l.place, l.picture);
                    let r = p.region;
                    let (s, (ox, oy)) = (r.src, r.offset);
                    let hash = img.rgba.iter().fold(14695981039346656037u64, |a, &b| {
                        (a ^ b as u64).wrapping_mul(1099511628211)
                    });
                    let half = |bottom| l.half(0, 0, bottom).map_or(-1, i64::from);
                    if i != 0 {
                        write!(out, ";")?;
                    }
                    write!(
                        out,
                        "{},{},{},{},{},{},{},{},{},{},{},{},{ox},{oy},{},{},{},{},{},{},{hash}",
                        l.top,
                        p.col,
                        r.cols,
                        r.rows,
                        p.pid,
                        p.z,
                        p.sixel as u8,
                        p.removed,
                        s.x,
                        s.y,
                        s.w,
                        s.h,
                        img.id,
                        img.number,
                        img.width,
                        img.height,
                        half(false),
                        half(true)
                    )?;
                }
            }
        }
        writeln!(out)?;
    }
    Ok(())
}
