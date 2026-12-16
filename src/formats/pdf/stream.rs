//! PDF stream filters. Every stage consumes the same decoded-byte budget,
//! including failed requests. Terminal image filters stay with the image
//! decoder, where dimensions and colour space are available.
use super::{
    MAX_STREAM, Result,
    object::{Pdf, Value},
};
use std::borrow::Cow;

pub(super) fn filters<'a>(file: &'a Pdf, dict: &'a Value) -> Vec<(&'a str, &'a Value)> {
    let spec = file.field(dict, "Filter");
    let params = file.field(dict, "DecodeParms");
    match spec {
        Value::Name(k) => vec![(k, params)],
        Value::Array(a) => a
            .iter()
            .enumerate()
            .take(9)
            .map(|(i, x)| {
                let d = if matches!(params, Value::Array(_)) {
                    file.resolve(params.at(i))
                } else {
                    params
                };
                (file.resolve(x).name(), d)
            })
            .collect(),
        _ => vec![],
    }
}
pub(super) fn decode<'a>(
    file: &Pdf,
    dict: &Value,
    src: &'a [u8],
    budget: &mut usize,
    image: bool,
    stop: &dyn Fn() -> bool,
) -> Result<Cow<'a, [u8]>> {
    decode_stream(file, dict, src, budget, image, stop, None)
}
pub(super) const UNVERIFIED: &str = "Unverified PDF content — checksum missing";
pub(super) fn content<'a>(
    file: &'a Pdf,
    id: usize,
    budget: &mut usize,
    stop: &dyn Fn() -> bool,
    unverified: &mut bool,
) -> Result<Cow<'a, [u8]>> {
    let data = file.raw(id).ok_or("Missing PDF stream")?;
    decode_stream(
        file,
        file.lookup(id),
        data,
        budget,
        false,
        stop,
        Some(unverified),
    )
}
fn decode_stream<'a>(
    file: &Pdf,
    dict: &Value,
    src: &'a [u8],
    budget: &mut usize,
    image: bool,
    stop: &dyn Fn() -> bool,
    mut content: Option<&mut bool>,
) -> Result<Cow<'a, [u8]>> {
    const LARGE: &str = "PDF stream limit";
    if src.len() > (*budget).min(MAX_STREAM) {
        return Err(LARGE);
    }
    let mut data = Cow::Borrowed(src);
    let stages = filters(file, dict);
    if stages.len() > 8 {
        return Err("Too many PDF filters");
    }
    let mut total = src.len();
    for (key, params) in stages {
        let limit = (*budget).min(MAX_STREAM);
        let stage = match key {
            "FlateDecode" | "Fl" => {
                let zlib = |d: &[u8], c: Option<&mut bool>| {
                    crate::formats::inflate::zlib_checked(d, limit, stop, c)
                };
                let first = zlib(&data, content.as_deref_mut());
                // A stale /Length leaves the EOL before `endstream` after
                // the Adler-32 trailer. Retry the raw range without it.
                let eol = data.strip_suffix(b"\r\n").or_else(|| {
                    data.strip_suffix(b"\n")
                        .or_else(|| data.strip_suffix(b"\r"))
                });
                match (first, eol) {
                    (Err(e), Some(trimmed)) if matches!(data, Cow::Borrowed(_)) => {
                        zlib(trimmed, content.as_deref_mut()).map_err(|_| e)
                    }
                    (first, _) => first,
                }
            }
            "LZWDecode" | "LZW" => lzw(
                &data,
                limit,
                file.field(params, "EarlyChange").int() != Some(0),
            ),
            "ASCIIHexDecode" | "AHx" => hex(&data, limit),
            "ASCII85Decode" | "A85" => ascii85(&data, limit),
            "RunLengthDecode" | "RL" => rle(&data, limit),
            "DCTDecode" | "DCT" | "CCITTFaxDecode" | "CCF" | "JPXDecode" | "JBIG2Decode"
                if image =>
            {
                break;
            }
            "CCITTFaxDecode" | "CCF" => {
                let w = file.field(params, "Columns").int().unwrap_or(1728);
                let rows = file
                    .field(params, "Rows")
                    .int()
                    .or_else(|| file.field(dict, "Height").int())
                    .unwrap_or(0);
                if w == 0 || rows == 0 || w.div_ceil(8) > limit / rows {
                    Err(LARGE)
                } else {
                    super::fax::decode(&data, params, w, rows).ok_or("Invalid CCITT stream")
                }
            }
            _ => Err("Unsupported PDF stream filter"),
        };
        let stage = stage.inspect_err(|_| {
            *budget = budget.saturating_sub(limit.min(data.len().saturating_mul(16).max(65536)));
        })?;
        total = total.max(stage.len());
        data = Cow::Owned(
            if matches!(key, "FlateDecode" | "Fl" | "LZWDecode" | "LZW") {
                predictor(file, params, stage, stop, content.is_some())
                    .inspect_err(|_| *budget = budget.saturating_sub(total))?
            } else {
                stage
            },
        );
    }
    *budget = budget.checked_sub(total).ok_or(LARGE)?;
    Ok(data)
}
const BAD: &str = "Damaged or oversized PDF stream";
fn hex(data: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut v = vec![];
    let mut hi = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        if super::white(b) {
            continue;
        }
        if v.len() >= max {
            return Err(BAD);
        }
        let n = (b as char).to_digit(16).ok_or(BAD)? as u8;
        if let Some(a) = hi.take() {
            v.push(a * 16 + n)
        } else {
            hi = Some(n)
        }
    }
    if let Some(a) = hi {
        v.push(a * 16)
    }
    Ok(v)
}
fn ascii85(data: &[u8], max: usize) -> Result<Vec<u8>> {
    let (mut value, mut n) = (0u64, 0usize);
    let mut out = vec![];
    for &b in data.strip_prefix(b"<~").unwrap_or(data) {
        if b == b'~' {
            break;
        }
        if super::white(b) {
            continue;
        }
        if b == b'z' && n == 0 {
            out.extend([0; 4])
        } else if (b'!'..=b'u').contains(&b) {
            value = value * 85 + (b - b'!') as u64;
            n += 1;
            if n == 5 {
                out.extend(u32::try_from(value).map_err(|_| BAD)?.to_be_bytes());
                n = 0;
                value = 0
            }
        } else {
            return Err(BAD);
        }
        if out.len() > max {
            return Err(BAD);
        }
    }
    if n == 1 {
        return Err(BAD);
    }
    if n > 1 {
        for _ in n..5 {
            value = value * 85 + 84
        }
        out.extend_from_slice(&(value as u32).to_be_bytes()[..n - 1])
    }
    if out.len() > max {
        return Err(BAD);
    }
    Ok(out)
}
fn rle(mut data: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut out = vec![];
    while let Some((&n, rest)) = data.split_first() {
        if n == 128 {
            break;
        }
        if n < 128 {
            let (part, tail) = rest.split_at_checked(1 + n as usize).ok_or(BAD)?;
            out.extend_from_slice(part);
            data = tail
        } else {
            let (&c, tail) = rest.split_first().ok_or(BAD)?;
            out.resize(out.len() + 257 - n as usize, c);
            data = tail
        }
        if out.len() > max {
            return Err(BAD);
        }
    }
    Ok(out)
}
fn lzw(data: &[u8], max: usize, early: bool) -> Result<Vec<u8>> {
    let mut out = Vec::<u8>::new();
    let mut table = vec![(0usize, 0usize); 4096];
    let (mut bit, mut size, mut next) = (0usize, 9usize, 258usize);
    let mut prev = None;
    while bit + size <= data.len() * 8 {
        let offset = bit / 8;
        let mut word = 0usize;
        for i in 0..3 {
            word = word * 256 + data.get(offset + i).copied().unwrap_or(0) as usize
        }
        let code = (word >> (24 - size - bit % 8)) & ((1 << size) - 1);
        bit += size;
        let old = out.len();
        match code {
            256 => {
                size = 9;
                next = 258;
                prev = None;
                continue;
            }
            257 => break,
            0..=255 => out.push(code as u8),
            _ if code < next => {
                let (i, len) = table[code];
                if old + len > max || i + len > old {
                    return Err(BAD);
                }
                out.extend_from_within(i..i + len);
            }
            _ if code == next => {
                let p = prev.ok_or(BAD)?;
                if old + (old - p) + 1 > max {
                    return Err(BAD);
                }
                out.extend_from_within(p..old);
                out.push(out[p])
            }
            _ => return Err(BAD),
        }
        if out.len() > max {
            return Err(BAD);
        }
        if let Some(start) = prev
            && next < 4096
        {
            table[next] = (start, old - start + 1);
            next += 1;
            if next + usize::from(early) == 1 << size && size < 12 {
                size += 1
            }
        }
        prev = Some(old);
    }
    Ok(out)
}
pub(super) fn bits(s: &[u8], bit: usize, n: usize) -> Option<u16> {
    let pos = bit / 8;
    if n == 8 && bit.is_multiple_of(8) {
        return Some(*s.get(pos)? as u16);
    }
    if n == 16 && bit.is_multiple_of(8) {
        return Some(u16::from_be_bytes([*s.get(pos)?, *s.get(pos + 1)?]));
    }
    if n > 8 || n + bit % 8 > 8 {
        return None;
    }
    Some(((*s.get(pos)? as u16) >> (8 - n - bit % 8)) & ((1 << n) - 1))
}
fn predictor(
    file: &Pdf,
    d: &Value,
    mut src: Vec<u8>,
    stop: &dyn Fn() -> bool,
    content: bool,
) -> Result<Vec<u8>> {
    let get = |k, default| file.field(d, k).int().unwrap_or(default);
    let method = get("Predictor", 1);
    if method <= 1 {
        return Ok(src);
    }
    let (n, b, w) = (
        get("Colors", 1),
        get("BitsPerComponent", 8),
        get("Columns", 1),
    );
    if !(1..=32).contains(&n) || w == 0 || !matches!(b, 1 | 2 | 4 | 8 | 16) {
        return Err(BAD);
    }
    // A page's operators may end partway through a predictor row. Bound
    // work and scratch space by actual bytes, including when the claimed
    // row is far wider. Binary resources still require complete rows.
    let w = if content {
        w.min((src.len() * 8).div_ceil(n * b).max(1))
    } else {
        w
    };
    if w > 65536 {
        return Err(BAD);
    }
    let width = (w * n * b).div_ceil(8);
    let step = (n * b).div_ceil(8);
    if method == 2 {
        if !content && !src.len().is_multiple_of(width) || b == 16 && !src.len().is_multiple_of(2) {
            return Err(BAD);
        }
        for (i, row) in src.chunks_mut(width).enumerate() {
            if (width >= 65536 || i.is_multiple_of(32)) && stop() {
                return Err("Cancelled");
            }
            for k in n..(w * n).min(row.len() * 8 / b) {
                let i = k * b;
                let val = bits(row, i, b)
                    .ok_or(BAD)?
                    .wrapping_add(bits(row, i - n * b, b).ok_or(BAD)?);
                if b == 16 {
                    row[i / 8..i / 8 + 2].copy_from_slice(&val.to_be_bytes())
                } else {
                    let shift = 8 - b - i % 8;
                    let mask = (((1u16 << b) - 1) << shift) as u8;
                    row[i / 8] = (row[i / 8] & !mask) | (((val as u8) << shift) & mask)
                }
            }
        }
        return Ok(src);
    }
    if !(10..=15).contains(&method) || !content && !src.len().is_multiple_of(width + 1) {
        return Err(BAD);
    }
    let mut prev = vec![0; width];
    let mut out = 0;
    for (i, start) in (0..src.len()).step_by(width + 1).enumerate() {
        if (width >= 65536 || i.is_multiple_of(32)) && stop() {
            return Err("Cancelled");
        }
        let filter = src[start];
        let n = width.min(src.len() - start - 1);
        if n == 0 {
            return Err(BAD);
        }
        let row = &mut src[start + 1..start + 1 + n];
        crate::formats::image::unfilter(filter, row, &prev[..n], step)?;
        prev[..n].copy_from_slice(row);
        src.copy_within(start + 1..start + 1 + n, out);
        out += n;
    }
    src.truncate(out);
    Ok(src)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_are_bounded() {
        assert_eq!(
            ascii85(b"87cURD_*#TDfTZ)+T~>", 99).unwrap(),
            b"Hello, world!"
        );
        assert_eq!(hex(b"61 62 6>", 3).unwrap(), [97, 98, 96]);
        assert_eq!(
            rle(&[1, 17, 23, 254, 14, 128], 5).unwrap(),
            [17, 23, 14, 14, 14]
        );
        assert!(ascii85(b"zzz", 10).is_err());
        assert!(rle(&[129, 4], 8).is_err());
        let mut bits = String::new();
        for code in [256, 65, 66, 258, 260, 257] {
            bits += &format!("{code:09b}")
        }
        bits += "00";
        let packed = bits
            .as_bytes()
            .as_chunks::<8>()
            .0
            .iter()
            .map(|v| u8::from_str_radix(std::str::from_utf8(v).unwrap(), 2).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(lzw(&packed, 8, true).unwrap(), b"ABABABA");
        assert!(lzw(&packed, 6, false).is_err());
    }
}
