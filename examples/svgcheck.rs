//! Job protocol used by CMeDit's docs/plans/bench/svgcheck.sh.
use cmedit_rs::{
    formats::svg,
    vector::{self, Matrix},
};
use std::{
    fs,
    io::{self, BufRead, Read, Write},
    time::Instant,
};
fn run(path: &str, w: &str, h: &str, out: &str) -> Result<(), Box<dyn std::error::Error>> {
    let (w, h) = (w.parse::<usize>()?, h.parse::<usize>()?);
    let mut data = vec![];
    fs::File::open(path)?
        .take(svg::LIMIT as u64 + 1)
        .read_to_end(&mut data)?;
    let start = Instant::now();
    let scene = svg::parse_with_fonts(
        &svg::decode(&data)?,
        &|_| None,
        &cmedit_rs::platform::fonts::resolve,
        &|| false,
    )?;
    let parsed = start.elapsed().as_secs_f64() * 1000.;
    let scale = w as f32 / scene.width.round().max(1.);
    let start = Instant::now();
    let result = vector::render(&scene, w, h, Matrix::scale(scale, scale), [0; 4], &|| false)?;
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    let mut file = fs::File::create(out)?;
    writeln!(
        file,
        "P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR"
    )?;
    file.write_all(result.image.pixels.as_flattened())?;
    let mut notes = scene.warnings;
    if result.exhausted {
        notes.push("work limit".into())
    }
    if result.skipped > 0 {
        notes.push(format!("{} skipped", result.skipped))
    }
    if notes.is_empty() {
        notes.push("-".into())
    }
    println!("OK {path} {parsed:.3} {elapsed:.3} {}", notes.join(", "));
    Ok(())
}
fn main() -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        let line = line?;
        if let [p, w, h, dest] = line.split_whitespace().collect::<Vec<_>>().as_slice()
            && let Err(e) = run(p, w, h, dest)
        {
            println!("LEFT {p} {e}")
        }
    }
    Ok(())
}
