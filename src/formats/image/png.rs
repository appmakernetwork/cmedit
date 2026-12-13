use super::{Image, Result, area};
use crate::formats::inflate::{crc32, zlib};
pub(super) const MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
fn u32be(data: &[u8]) -> u32 {
    u32::from_be_bytes(data[..4].try_into().unwrap())
}
fn u16be(data: &[u8]) -> u16 {
    u16::from_be_bytes(data[..2].try_into().unwrap())
}
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let (pa, pb, pc) = (
        (p - a as i32).abs(),
        (p - b as i32).abs(),
        (p - c as i32).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}
pub(crate) fn unfilter(filter: u8, row: &mut [u8], prev: &[u8], step: usize) -> Result<()> {
    if filter == 0 {
        return Ok(());
    }
    for i in 0..row.len() {
        let a = if i >= step { row[i - step] } else { 0 };
        let b = prev[i];
        let c = if i >= step { prev[i - step] } else { 0 };
        let diff = match filter {
            1 => a,
            2 => b,
            3 => ((a as u16 + b as u16) / 2) as u8,
            4 => paeth(a, b, c),
            _ => return Err("Unsupported PNG filter"),
        };
        row[i] = row[i].wrapping_add(diff);
    }
    Ok(())
}
const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];
pub fn read(bytes: &[u8]) -> Result<Image> {
    let mut chunks = &bytes[8..];
    let mut header = None;
    let mut palette = &[][..];
    let mut alpha = &[][..];
    let mut compressed = vec![];
    let mut ended = false;
    for i in 0..100_000 {
        if chunks.len() < 12 {
            return Err("Truncated PNG");
        }
        let len = u32be(chunks) as usize;
        if len > chunks.len() - 12 {
            return Err("Truncated PNG chunk");
        }
        let kind = &chunks[4..8];
        let body = &chunks[8..8 + len];
        if crc32(&chunks[4..8 + len]) != u32be(&chunks[8 + len..]) {
            return Err("Bad PNG checksum");
        }
        chunks = &chunks[len + 12..];
        match kind {
            b"IHDR" if i == 0 && len == 13 => header = Some(body),
            b"PLTE" if len <= 768 && len.is_multiple_of(3) => palette = body,
            b"tRNS" if len <= 256 => alpha = body,
            b"IDAT" => compressed.extend_from_slice(body),
            b"IEND" if len == 0 => {
                ended = true;
                break;
            }
            _ if kind[0] & 32 != 0 => (),
            _ => return Err("Unsupported or malformed PNG chunk"),
        }
    }
    if !ended {
        return Err("Missing PNG end");
    }
    let header = header.ok_or("Missing PNG header")?;
    let (w, h) = (u32be(header) as usize, u32be(&header[4..]) as usize);
    area(w, h)?;
    let depth = header[8] as usize;
    let mode = header[9];
    let channels = match (mode, depth) {
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
        (2, 8 | 16) => 3,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return Err("Invalid PNG depth or colour type"),
    };
    if header[10..12] != [0, 0] || header[12] > 1 {
        return Err("Unsupported PNG encoding");
    }
    let passes: &[_] = if header[12] == 1 {
        &ADAM7
    } else {
        &[(0, 0, 1, 1)]
    };
    let stride = |n: usize| (n * channels * depth).div_ceil(8);
    let mut size = 0;
    for &(x, y, dx, dy) in passes {
        if x < w && y < h {
            size += (1 + stride((w - x).div_ceil(dx))) * (h - y).div_ceil(dy);
        }
    }
    if size > 96 * 1024 * 1024 {
        return Err("PNG exceeds decoded byte limit");
    }
    let mut decoded = zlib(&compressed, size)?;
    if decoded.len() != size {
        return Err("Incomplete PNG raster");
    }
    drop(compressed);
    let mut img = Image::new(w, h, "PNG")?;
    let mut src = &mut decoded[..];
    for &(x0, y0, dx, dy) in passes {
        if x0 >= w || y0 >= h {
            continue;
        }
        let n = (w - x0).div_ceil(dx);
        let len = stride(n);
        let mut prev = vec![0u8; len];
        for y in (y0..h).step_by(dy) {
            let (data, tail) = src.split_at_mut(len + 1);
            src = tail;
            let filter = data[0];
            let row = &mut data[1..];
            unfilter(filter, row, &prev, stride(1))?;
            prev.copy_from_slice(row);
            let sample = |i: usize| -> u16 {
                match depth {
                    16 => u16be(&row[2 * i..]),
                    8 => row[i] as u16,
                    _ => {
                        ((row[i * depth / 8] >> (8 - depth - (i * depth % 8))) & ((1 << depth) - 1))
                            as u16
                    }
                }
            };
            let byte = |v: u16| -> u8 {
                match depth {
                    16 => (v >> 8) as u8,
                    8 => v as u8,
                    _ => (v * 255 / ((1 << depth) - 1)) as u8,
                }
            };
            for i in 0..n {
                let j = i * channels;
                let r = sample(j);
                let p = match mode {
                    0 | 4 => {
                        let v = byte(r);
                        let a = if mode == 4 {
                            byte(sample(j + 1))
                        } else if alpha.len() == 2 && r == u16be(alpha) {
                            0
                        } else {
                            255
                        };
                        [v, v, v, a]
                    }
                    3 => {
                        let i = r as usize;
                        let p = palette
                            .get(3 * i..3 * i + 3)
                            .ok_or("PNG palette index out of range")?;
                        [p[0], p[1], p[2], alpha.get(i).copied().unwrap_or(255)]
                    }
                    _ => {
                        let g = sample(j + 1);
                        let b = sample(j + 2);
                        let a = if mode == 6 {
                            byte(sample(j + 3))
                        } else if alpha.len() == 6
                            && [r, g, b] == [u16be(alpha), u16be(&alpha[2..]), u16be(&alpha[4..])]
                        {
                            0
                        } else {
                            255
                        };
                        [byte(r), byte(g), byte(b), a]
                    }
                };
                img.pixels[y * w + x0 + i * dx] = p;
            }
        }
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn predictors() {
        for filter in 0..5 {
            let mut data = [10, 20, 30];
            unfilter(filter, &mut data, &[1, 2, 3], 1).unwrap();
            assert_eq!(
                data,
                [
                    [10, 20, 30],
                    [10, 30, 60],
                    [11, 22, 33],
                    [10, 26, 44],
                    [11, 31, 61]
                ][filter as usize]
            );
        }
    }
}
