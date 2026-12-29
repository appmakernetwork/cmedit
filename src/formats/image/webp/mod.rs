//! WebP stills and the first frame of animated files. Each RIFF chunk and
//! embedded frame is confined to its own payload.
use super::{Image, Result, area};
mod lossless;
mod tables;
mod vp8;

pub(crate) fn sniff(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
}
fn le24(data: &[u8]) -> usize {
    usize::from(data[0]) | (usize::from(data[1]) << 8) | (usize::from(data[2]) << 16)
}

#[derive(Default)]
struct Chunks<'a> {
    lossless: Option<&'a [u8]>,
    lossy: Option<&'a [u8]>,
    alpha: Option<&'a [u8]>,
    canvas: Option<&'a [u8]>,
    frame: Option<&'a [u8]>,
}
impl<'a> Chunks<'a> {
    fn parse(mut data: &'a [u8]) -> Result<Self> {
        let mut result = Self::default();
        let mut count = 0;
        while !data.is_empty() {
            count += 1;
            if count > 65536 {
                return Err("Too many WebP chunks");
            }
            let (head, tail) = data
                .split_at_checked(8)
                .ok_or("Truncated WebP chunk header")?;
            let size = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
            let (body, rest) = tail.split_at_checked(size).ok_or("Truncated WebP chunk")?;
            let slot = match &head[..4] {
                b"VP8L" => Some(&mut result.lossless),
                b"VP8 " => Some(&mut result.lossy),
                b"ALPH" => Some(&mut result.alpha),
                b"VP8X" => Some(&mut result.canvas),
                b"ANMF" => Some(&mut result.frame),
                _ => None,
            };
            if let Some(slot) = slot {
                slot.get_or_insert(body);
            }
            data = rest.get(size & 1..).unwrap_or_default();
        }
        Ok(result)
    }
    fn still(&self, stop: &dyn Fn() -> bool) -> Result<Image> {
        if let Some(data) = self.lossless {
            return lossless::read(data, stop);
        }
        let data = self.lossy.ok_or("Missing WebP image")?;
        let mut image = vp8::read(data, stop)?;
        if let Some(alpha) = self.alpha {
            apply_alpha(&mut image, alpha, stop)?;
        }
        Ok(image)
    }
}

pub(super) fn read(bytes: &[u8], stop: &dyn Fn() -> bool) -> Result<Image> {
    let size = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if size < 4 {
        return Err("Invalid WebP container");
    }
    let chunks = Chunks::parse(bytes[8..].get(4..size).ok_or("Truncated WebP file")?)?;
    if chunks.lossless.is_some() || chunks.lossy.is_some() {
        return chunks.still(stop);
    }
    let (head, frame) = chunks
        .frame
        .and_then(|p| p.split_at_checked(16))
        .ok_or("Missing WebP frame")?;
    let img = Chunks::parse(frame)?.still(stop)?;
    let Some(info) = chunks.canvas.filter(|p| p.len() >= 10) else {
        return Ok(img);
    };
    let (w, h) = (1 + le24(&info[4..]), 1 + le24(&info[7..]));
    if w == img.width && h == img.height {
        return Ok(img);
    }
    area(w, h)?;
    let mut out = Image::new(w, h, "WebP")?;
    let (x, y) = (2 * le24(head), 2 * le24(&head[3..]));
    let count = w.saturating_sub(x).min(img.width);
    if count > 0 {
        for (dest, src) in out
            .pixels
            .chunks_exact_mut(w)
            .skip(y)
            .zip(img.pixels.chunks_exact(img.width))
        {
            dest[x..x + count].copy_from_slice(&src[..count]);
        }
    }
    Ok(out)
}

fn apply_alpha(img: &mut Image, chunk: &[u8], stop: &dyn Fn() -> bool) -> Result<()> {
    let (&hdr, body) = chunk.split_first().ok_or("Missing WebP alpha header")?;
    let w = img.width;
    let out = &mut img.pixels;
    match hdr & 3 {
        0 => {
            if body.len() < out.len() {
                return Err("Truncated WebP alpha");
            }
            for (p, &v) in out.iter_mut().zip(body) {
                p[3] = v
            }
        }
        1 => {
            let plane = lossless::stream(body, w, img.height, stop)?;
            for (p, a) in out.iter_mut().zip(plane.pixels) {
                p[3] = a[1]
            }
        }
        _ => return Err("Unsupported WebP alpha compression"),
    }
    let filter = (hdr >> 2) & 3;
    if filter != 0 {
        for i in 1..out.len() {
            if i & 65535 == 0 && stop() {
                return Err("Image decoding cancelled");
            }
            let v = if i < w {
                out[i - 1][3]
            } else if filter == 2 || i % w == 0 {
                out[i - w][3]
            } else if filter == 1 {
                out[i - 1][3]
            } else {
                (out[i - 1][3] as i16 + out[i - w][3] as i16 - out[i - w - 1][3] as i16)
                    .clamp(0, 255) as u8
            };
            out[i][3] = out[i][3].wrapping_add(v);
        }
    }
    Ok(())
}
