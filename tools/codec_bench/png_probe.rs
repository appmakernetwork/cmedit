//! Additional controls for the standalone PNG experiment only.
use super::{Pixels, Result};
use png::{BitDepth, ColorType, Decoder, Transformations};
use std::{
    fs::File,
    io::{BufRead, BufReader, Cursor, Seek},
    path::Path,
    sync::Arc,
};

pub(super) fn decode(name: &str, path: &Path, source: Option<&[u8]>) -> Result<Pixels> {
    if name == "editor" {
        assert!(source.is_none());
        let doc = cmedit::file::open_view(path, true, false)?;
        let pic = doc.image.ok_or("document has no image")?;
        return Ok(Pixels::Editor(
            Arc::try_unwrap(pic).map_err(|_| "shared image")?,
        ));
    }
    let rgba = name == "png";
    match source {
        Some(bytes) => read(Cursor::new(bytes), rgba),
        None => read(BufReader::new(File::open(path)?), rgba),
    }
}

fn read(reader: impl BufRead + Seek, rgba: bool) -> Result<Pixels> {
    let mut decoder = Decoder::new(reader);
    let mut flags = Transformations::normalize_to_color8();
    if rgba {
        flags |= Transformations::ALPHA;
    }
    decoder.set_transformations(flags);
    let mut reader = decoder.read_info()?;
    let (w, h) = reader.info().size();
    let (w, h) = (w as usize, h as usize);
    let (color, depth) = reader.output_color_type();
    if w == 0 || h == 0 || w > 16 * 1024 * 1024 / h || depth != BitDepth::Eight {
        return Err("unsupported PNG comparison dimensions or depth".into());
    }
    let mut pixels = vec![
        0;
        if rgba {
            4 * w * h
        } else {
            reader.output_buffer_size().ok_or("invalid buffer size")?
        }
    ];
    if rgba && color == ColorType::GrayscaleAlpha {
        // Expand grayscale in place so the direct path never needs two rasters.
        reader.next_frame(&mut pixels[..2 * w * h])?;
        for i in (0..w * h).rev() {
            let (g, a) = (pixels[2 * i], pixels[2 * i + 1]);
            pixels[4 * i..4 * i + 4].copy_from_slice(&[g, g, g, a]);
        }
    } else {
        let frame = reader.next_frame(&mut pixels)?;
        if frame.buffer_size() != pixels.len() || rgba && color != ColorType::Rgba {
            return Err("unexpected PNG frame layout".into());
        }
    }
    reader.finish()?;
    Ok(Pixels::Raw(w, h, pixels))
}
