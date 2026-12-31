//! Whole-process 144 dpi first-page test. Write the same RGB PPM as
//! pdftoppm, including row conversion and output time in both measurements.
use cmedit::{
    formats::pdf::Pdf,
    platform::fonts,
    vector::{self, Matrix},
};
use std::{
    env, fs,
    io::{self, Write},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = env::args_os().nth(1).ok_or("Expected one PDF")?;
    let document = Pdf::open(fs::read(path)?)?;
    #[cfg(baseline)]
    let page = document.render(0, &fonts::resolve, &|| false)?;
    #[cfg(not(baseline))]
    let page = fonts::render_page(&document, 0, &|| false)?;
    let w = (page.width * 2.).ceil() as usize;
    let h = (page.height * 2.).ceil() as usize;
    let out = vector::render(&page, w, h, Matrix::scale(2., 2.), [255; 4], &|| false)?;
    if !page.warnings.is_empty() || out.skipped != 0 || out.exhausted {
        return Err(format!("Incomplete page {:?}", page.warnings).into());
    }
    let mut writer = io::BufWriter::new(io::stdout().lock());
    writeln!(writer, "P6\n{w} {h}\n255")?;
    let mut row = vec![[0u8; 3]; w];
    for src in out.image.pixels.chunks_exact(w) {
        for (rgb, pixel) in row.iter_mut().zip(src) {
            rgb.copy_from_slice(&pixel[..3]);
        }
        writer.write_all(row.as_flattened())?;
    }
    writer.flush()?;
    Ok(())
}
