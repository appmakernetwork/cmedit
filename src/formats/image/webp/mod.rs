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
    fn still(&self, stop: &(dyn Fn() -> bool + Sync)) -> Result<Image> {
        if let Some(data) = self.lossless {
            return lossless::read(data, stop);
        }
        let data = self.lossy.ok_or("Missing WebP image")?;
        vp8::read(data, self.alpha, stop)
    }
}

pub(super) fn read(bytes: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Image> {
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

// Decode ALPH into the final allocation before VP8 fills RGB. In particular
// VP8L carries alpha in green. Keep it there until the final colour
// conversion instead of copying or allocating a second plane.
fn alpha_plane(w: usize, h: usize, chunk: &[u8], stop: &dyn Fn() -> bool) -> Result<Image> {
    let (&hdr, body) = chunk.split_first().ok_or("Missing WebP alpha header")?;
    let mut img = match hdr & 3 {
        0 => {
            if body.len() < w * h {
                return Err("Truncated WebP alpha");
            }
            let mut img = Image::new(w, h, "WebP")?;
            for (row, alpha) in img.pixels.chunks_exact_mut(w).zip(body.chunks_exact(w)) {
                if stop() {
                    return Err("Image decoding cancelled");
                }
                for (p, &v) in row.iter_mut().zip(alpha) {
                    p[1] = v
                }
            }
            img
        }
        1 => lossless::stream(body, w, h, stop)?,
        _ => return Err("Unsupported WebP alpha compression"),
    };
    let filter = (hdr >> 2) & 3;
    if filter != 0 {
        let (top, tail) = img.pixels.split_at_mut(w);
        for x in 1..w {
            top[x][1] = top[x][1].wrapping_add(top[x - 1][1]);
        }
        let mut above: &[_] = top;
        for row in tail.chunks_exact_mut(w) {
            if stop() {
                return Err("Image decoding cancelled");
            }
            row[0][1] = row[0][1].wrapping_add(above[0][1]);
            for x in 1..w {
                let v = match filter {
                    1 => row[x - 1][1],
                    2 => above[x][1],
                    _ => (row[x - 1][1] as i16 + above[x][1] as i16 - above[x - 1][1] as i16)
                        .clamp(0, 255) as u8,
                };
                row[x][1] = row[x][1].wrapping_add(v);
            }
            above = row;
        }
    }
    Ok(img)
}
