//! Same per-point trace as CMeDit's HintCheck.hs, in 26.6 pixel units.
use cmedit_rs::vector::font::{Face, hint::Size};
use std::{
    env, fs,
    io::{self, Write},
};
fn main() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let face = Face::parse(fs::read(args.next().unwrap())?.into(), 0).expect("Invalid face");
    let size = args.next().unwrap().parse().unwrap();
    let lo = args.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let hi = args
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or(face.count - 1);
    let mut out = io::BufWriter::new(io::stdout().lock());
    let Some(hint) = Size::new(&face, size, size) else {
        writeln!(out, "unhinted")?;
        return Ok(());
    };
    for i in lo..=hi {
        if let Some(ys) = hint.vertical_points(&face, i) {
            write!(out, "{i} {}", ys.len())?;
            for y in ys {
                write!(out, " {y}")?
            }
            writeln!(out)?
        } else {
            writeln!(out, "{i} none")?
        }
    }
    Ok(())
}
