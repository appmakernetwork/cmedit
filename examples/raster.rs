//! Test adapter. Input is an encoded fixture, output is the decoded RGBA stream.
use std::io::{self, Read, Write};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use cmedit_rs::formats::image;
    let mut data = Vec::new();
    io::stdin()
        .lock()
        .take(image::MAX_FILE as u64 + 1)
        .read_to_end(&mut data)?;
    let img = image::read(&data)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    writeln!(out, "{} {}", img.width, img.height)?;
    out.write_all(img.pixels.as_flattened())?;
    Ok(())
}
