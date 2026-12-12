//! GIF87a and GIF89a first-frame decoder. LZW dictionary entries link only to
//! earlier entries, so a 4096-byte stack suffices for a complete expansion.
use super::{Image, Result, area};

fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (part, rest) = data.split_at_checked(n).ok_or("Incomplete GIF")?;
    *data = rest;
    Ok(part)
}
fn u16le(data: &[u8]) -> usize {
    u16::from_le_bytes([data[0], data[1]]) as usize
}
fn palette<'a>(data: &mut &'a [u8], flag: u8) -> Result<&'a [u8]> {
    if flag & 128 == 0 {
        Ok(&[])
    } else {
        take(data, 6 << (flag & 7))
    }
}
fn blocks(data: &mut &[u8], mut dst: Option<&mut Vec<u8>>) -> Result<()> {
    loop {
        let len = take(data, 1)?[0] as usize;
        if len == 0 {
            return Ok(());
        }
        let value = take(data, len)?;
        if let Some(buf) = &mut dst {
            buf.extend_from_slice(value)
        }
    }
}
fn decode(data: &[u8], bits: u8, count: usize) -> Result<Vec<u8>> {
    if !(2..=8).contains(&bits) {
        return Err("Invalid GIF code size");
    }
    let clear = 1usize << bits;
    let mut width = bits + 1;
    let mut next = clear + 2;
    let mut parent = [0usize; 4096];
    let mut suffix = [0u8; 4096];
    let mut stack = [0u8; 4096];
    let mut output = Vec::with_capacity(count);
    let mut previous = None;
    let mut pos = 0;
    let mut first = 0;
    while pos + width as usize <= data.len() * 8 {
        let i = pos / 8;
        let mut buf = 0usize;
        for (j, b) in data[i..].iter().take(3).enumerate() {
            buf |= (*b as usize) << (j * 8)
        }
        let code = (buf >> (pos % 8)) & ((1 << width) - 1);
        pos += width as usize;
        if code == clear {
            next = clear + 2;
            width = bits + 1;
            previous = None;
            continue;
        }
        if code == clear + 1 {
            return if output.len() == count {
                Ok(output)
            } else {
                Err("Incomplete GIF raster")
            };
        }
        if code > next {
            return Err("Invalid GIF code");
        }
        let mut n = 0;
        let mut cur = code;
        if code == next {
            cur = previous.ok_or("Missing GIF prefix")?;
            stack[0] = first;
            n += 1;
        }
        while cur >= clear {
            if n >= stack.len() || cur >= next || cur < clear + 2 {
                return Err("Invalid GIF dictionary chain");
            }
            stack[n] = suffix[cur];
            n += 1;
            cur = parent[cur];
        }
        if output.len() + n >= count {
            return Err("GIF exceeds frame size");
        }
        first = cur as u8;
        output.push(first);
        output.extend(stack[..n].iter().rev());
        if let Some(prev) = previous
            && next < 4096
        {
            parent[next] = prev;
            suffix[next] = first;
            next += 1;
            if next == (1 << width) && width < 12 {
                width += 1
            }
        }
        previous = Some(code);
    }
    Err("Missing GIF end code")
}
pub fn read(bytes: &[u8]) -> Result<Image> {
    let mut data = &bytes[6..];
    let head = take(&mut data, 7)?;
    let (w, h) = (u16le(head), u16le(&head[2..]));
    area(w, h)?;
    let global = palette(&mut data, head[4])?;
    let mut transparent = None;
    for _ in 0..100_000 {
        match take(&mut data, 1)?[0] {
            0x21 => {
                let label = take(&mut data, 1)?[0];
                if label == 0xf9 {
                    let ext = take(&mut data, 6)?;
                    if ext[0] != 4 || ext[5] != 0 {
                        return Err("Malformed GIF control extension");
                    }
                    transparent = (ext[1] & 1 != 0).then_some(ext[4]);
                } else {
                    blocks(&mut data, None)?
                }
            }
            0x2c => {
                let desc = take(&mut data, 9)?;
                let (x, y) = (u16le(desc), u16le(&desc[2..]));
                let (fw, fh) = (u16le(&desc[4..]), u16le(&desc[6..]));
                if fw == 0 || fh == 0 || x + fw > w || y + fh > h {
                    return Err("GIF frame out of bounds");
                }
                let local = palette(&mut data, desc[8])?;
                let colors = if local.is_empty() { global } else { local };
                let bits = take(&mut data, 1)?[0];
                let mut compressed = Vec::new();
                blocks(&mut data, Some(&mut compressed))?;
                let raster = decode(&compressed, bits, fw * fh)?;
                let mut image = Image::new(w, h, "GIF")?;
                let passes: &[(usize, usize)] = if desc[8] & 64 != 0 {
                    &[(0, 8), (4, 8), (2, 4), (1, 2)]
                } else {
                    &[(0, 1)]
                };
                let mut src = raster.into_iter();
                for &(first, step) in passes {
                    for row in (first..fh).step_by(step) {
                        for col in 0..fw {
                            let index = src.next().ok_or("Short GIF")?;
                            let n = index as usize * 3;
                            let rgb = colors.get(n..n + 3).ok_or("Bad GIF palette index")?;
                            let a = if transparent == Some(index) { 0 } else { 255 };
                            image.pixels[(row + y) * w + x + col] = [rgb[0], rgb[1], rgb[2], a];
                        }
                    }
                }
                return Ok(image);
            }
            _ => return Err("Missing GIF frame"),
        }
    }
    Err("Too many GIF extensions")
}
