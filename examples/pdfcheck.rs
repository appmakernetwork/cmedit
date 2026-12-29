//! Adapter for CMeDit's pdfrendercheck.sh. Tab-separated PDF page jobs.
use cmedit_rs::{
    formats::pdf::Pdf,
    platform::fonts,
    vector::{self, Matrix},
};
use std::{
    fs,
    io::{self, BufRead, Write},
    time::Instant,
};
fn run(input: &str, pg: &str, dpi: &str, out: &str) -> Result<(), Box<dyn std::error::Error>> {
    let file = Pdf::open(fs::read(input)?)?;
    let start = Instant::now();
    let page = file.render(
        pg.parse::<usize>()?.saturating_sub(1),
        &fonts::resolve,
        &|| false,
    )?;
    let parsed = start.elapsed().as_secs_f64() * 1000.;
    let scale = dpi.parse::<f32>()? / 72.;
    let (w, h) = (
        (page.width * scale - 0.001).ceil() as usize,
        (page.height * scale - 0.001).ceil() as usize,
    );
    let start = Instant::now();
    let output = vector::render(&page, w, h, Matrix::scale(scale, scale), [255; 4], &|| {
        false
    })?;
    let drawn = start.elapsed().as_secs_f64() * 1000.;
    let mut f = fs::File::create(out)?;
    writeln!(
        f,
        "P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR"
    )?;
    f.write_all(output.image.pixels.as_flattened())?;
    let mut notes = page.warnings;
    if output.exhausted {
        notes.push("raster budget exhausted".into())
    }
    if output.skipped > 0 {
        notes.push(format!("{} skipped", output.skipped))
    }
    if notes.is_empty() {
        notes.push("-".into())
    }
    println!(
        "OK\t{out}\t{parsed:.0}\t{drawn:.0}\t{}\t{}",
        page.nodes.len(),
        notes.join(", ")
    );
    Ok(())
}
fn main() -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        if let [input, pg, dpi, out] = line?.split('\t').collect::<Vec<_>>().as_slice()
            && let Err(e) = run(input, pg, dpi, out)
        {
            println!("LEFT\t{out}\t{e}")
        }
    }
    Ok(())
}
