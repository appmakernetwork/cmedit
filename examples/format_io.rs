//! Whole-process adapter for tools/format_bench.py. Use the same source in
//! both builds. Keep pixel and text validation outside the timed process.
use cmedit::{
    csv, file,
    formats::{
        image::{self, Encoding},
        pdf, svg, zip,
    },
    platform::fonts,
    vector::{self, Matrix},
};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let f = fs::File::open(path)?;
    let mut data = Vec::with_capacity(f.metadata()?.len().min(limit as u64) as usize);
    f.take(limit as u64 + 1).read_to_end(&mut data)?;
    if data.len() > limit {
        return Err("benchmark input exceeds format limit".into());
    }
    Ok(data)
}

fn render(
    path: &Path,
    pdf: bool,
    viewport: Option<(usize, usize)>,
    out: &mut impl Write,
) -> Result<()> {
    let (scene, scale, background) = if pdf {
        let pages = pdf::Pdf::open(bounded(path, pdf::MAX_FILE)?)?;
        (pages.render(0, &fonts::resolve, &|| false)?, 2., [255; 4])
    } else {
        let data = bounded(path, svg::LIMIT)?;
        let xml = svg::decode(&data)?;
        (
            svg::parse_with_fonts(&xml, &|_| None, &fonts::resolve, &|| false)?,
            1.,
            [0; 4],
        )
    };
    let (w, h, scale) = if let Some((w, h)) = viewport {
        // Match the independent, fixed-width icon audit (examples/svgcheck).
        if !(1..=1024).contains(&w) || !(1..=2048).contains(&h) {
            return Err("invalid icon viewport".into());
        }
        (w, h, w as f32 / scene.width.round().max(1.))
    } else {
        (
            (scene.width * scale).round() as usize,
            (scene.height * scale).round() as usize,
            scale,
        )
    };
    let result = vector::render(
        &scene,
        w,
        h,
        Matrix::scale(scale, scale),
        background,
        &|| false,
    )?;
    if !scene.warnings.is_empty() || result.exhausted || result.skipped != 0 {
        return Err(format!("incomplete render: {:?}", scene.warnings).into());
    }
    Encoding::Png.write(&result.image, out, || false)?;
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let op = args.next().ok_or("missing operation")?;
    let arg = args.next().ok_or("missing input")?;
    let path = Path::new(&arg);
    let mut out = io::BufWriter::new(io::stdout().lock());
    match op.to_str() {
        // Large photographs first show a scaled preview in the editor.
        // Request every sample when comparing full-resolution decoders.
        Some("full") => {
            let img = image::read(&bounded(path, image::MAX_FILE)?)?;
            out.write_all(img.pixels.as_flattened())?;
        }
        Some("frames") => {
            let data = bounded(path, image::MAX_FILE)?;
            for (frame, _) in image::read_frames_with(&data, &|| false)? {
                out.write_all(frame.pixels.as_flattened())?;
            }
        }
        Some("rgba" | "png" | "jpeg") => {
            let doc = file::open_view(path, true, false)?;
            let img = doc.image.as_deref().ok_or("expected image")?;
            if op == "rgba" {
                out.write_all(img.pixels.as_flattened())?;
            } else {
                let codec = if op == "png" {
                    Encoding::Png
                } else {
                    Encoding::Jpeg
                };
                codec.write(img, &mut out, || false)?;
            }
        }
        Some("pdf" | "svg") => render(path, op == "pdf", None, &mut out)?,
        Some("svg-icon") => {
            let mut dimension = || -> Result<usize> {
                Ok(args
                    .next()
                    .ok_or("missing icon size")?
                    .to_str()
                    .ok_or("invalid dimension")?
                    .parse()?)
            };
            render(path, false, Some((dimension()?, dimension()?)), &mut out)?;
        }
        Some("unpack") => {
            let mut zip = zip::Archive::open(fs::File::open(path)?)?;
            for i in 0..zip.entries.len() {
                if !zip.entries[i].directory {
                    let name = zip.entries[i].name.clone();
                    out.write_all(&zip.member(&name)?)?;
                }
            }
        }
        Some("table") => {
            let mut doc = file::open(path, false)?;
            doc.open_table()?;
            let table = doc.table.as_ref().ok_or("expected table")?;
            writeln!(out, "{} {}", table.rows(), table.cols())?;
        }
        Some("count") => {
            let doc = file::open(path, true)?;
            let mut rows = 0;
            csv::scan(
                &doc.buffer,
                doc.format.final_newline,
                ',',
                || false,
                |cell, _| {
                    rows = cell.row + 1;
                    true
                },
            )?;
            writeln!(out, "{rows}")?;
        }
        _ => return Err("unknown operation".into()),
    }
    out.flush()?;
    Ok(())
}
