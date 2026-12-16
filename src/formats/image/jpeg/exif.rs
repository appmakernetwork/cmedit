//! Read only the first EXIF APP1 before the scans. A camera thumbnail
//! is optional and does not confer validity on the enclosing JPEG.
use super::{Image, orientation, take, word};
use crate::dialog::Rect;

struct Header<'a> {
    stored: (usize, usize),
    exif: Option<&'a [u8]>,
}
impl Header<'_> {
    fn turn(&self) -> u8 {
        self.exif.and_then(orientation).unwrap_or(1)
    }
}
fn header(bytes: &[u8]) -> Option<Header<'_>> {
    let mut input = bytes.strip_prefix(&[255, 216])?;
    let (mut stored, mut exif) = (None, None);
    for _ in 0..512 {
        if input.is_empty() {
            break;
        }
        input = input.strip_prefix(&[255])?;
        while input.first() == Some(&255) {
            input = &input[1..];
        }
        let marker = take(&mut input, 1).ok()?[0];
        if matches!(marker, 0xda | 0xd9) {
            break;
        }
        if matches!(marker, 0xd0..=0xd8 | 1) {
            continue;
        }
        let len = word(take(&mut input, 2).ok()?).checked_sub(2)?;
        let body = take(&mut input, len).ok()?;
        match marker {
            0xc0..=0xc2 if len >= 6 => {
                if stored.is_some() {
                    return None;
                }
                stored = Some((word(&body[3..]), word(&body[1..])));
            }
            0xe1 if exif.is_none() && body.starts_with(b"Exif\0\0") => exif = Some(body),
            _ => {}
        }
    }
    let stored = stored?;
    (stored.0 > 0 && stored.1 > 0).then_some(Header { stored, exif })
}
pub fn dimensions(bytes: &[u8]) -> Option<(usize, usize)> {
    let h = header(bytes)?;
    let (w, height) = h.stored;
    Some(if h.turn() >= 5 { (height, w) } else { h.stored })
}
pub fn orientation_hint(data: &[u8]) -> u8 {
    header(data).map_or(1, |h| h.turn())
}
fn member(exif: &[u8]) -> Option<&[u8]> {
    let t = exif.strip_prefix(b"Exif\0\0")?;
    let le = match t.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let u16at = |i: usize| -> Option<usize> {
        let b = t.get(i..)?.get(..2)?.try_into().ok()?;
        Some(
            (if le {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            }) as usize,
        )
    };
    let u32at = |i: usize| -> Option<usize> {
        let b = t.get(i..)?.get(..4)?.try_into().ok()?;
        Some(
            (if le {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            }) as usize,
        )
    };
    let table = |at: usize| {
        let n = u16at(at)?;
        if at < 8 || n > 512 {
            return None;
        }
        let end = at + 2 + n * 12;
        Some(((at + 2..end).step_by(12), u32at(end)?))
    };
    let (_, next) = table(u32at(4)?)?;
    let (fields, _) = table(next)?;
    let (mut start, mut len) = (None, None);
    for i in fields {
        let id = u16at(i)?;
        if !matches!(id, 0x103 | 0x201 | 0x202) {
            continue;
        }
        if u32at(i + 4)? != 1 {
            return None;
        }
        let value = match u16at(i + 2)? {
            3 => u16at(i + 8)?,
            4 => u32at(i + 8)?,
            _ => return None,
        };
        match id {
            0x103 if value == 6 => {}
            0x201 if start.is_none() => start = Some(value),
            0x202 if len.is_none() => len = Some(value),
            _ => return None,
        }
    }
    let (start, len) = (start?, len?);
    if start < 8 || !(4..=65536).contains(&len) {
        return None;
    }
    let bytes = t.get(start..)?.get(..len)?;
    bytes.starts_with(&[255, 216]).then_some(bytes)
}

fn content(img: &Image, aspect: f64) -> Option<Rect> {
    let (w, h) = (img.width, img.height);
    let ratio = w as f64 / h as f64;
    if (ratio - aspect).abs() <= 0.02 * aspect {
        return Some(Rect { x: 0, y: 0, w, h });
    }
    let vertical = ratio < aspect;
    let (len, line, want) = if vertical {
        (h, w, w as f64 / aspect)
    } else {
        (w, h, h as f64 * aspect)
    };
    let extra = len as f64 - want;
    if extra < 1. {
        return None;
    }
    let dark = |&i: &usize| {
        (0..line).all(|j| {
            let p = img.pixels[if vertical { i * w + j } else { j * w + i }];
            p[0].max(p[1]).max(p[2]) <= 40
        })
    };
    let limit = extra.ceil() as usize + 1;
    let before = (0..len).take(limit).take_while(dark).count();
    let after = (0..len).rev().take(limit).take_while(dark).count();
    let keep = len.checked_sub(before + after)?;
    if keep == 0 || (keep as f64 - want).abs() > 1.5 {
        return None;
    }
    Some(if vertical {
        Rect {
            x: 0,
            y: before,
            w,
            h: keep,
        }
    } else {
        Rect {
            x: before,
            y: 0,
            w: keep,
            h,
        }
    })
}

/// Use a bounded embedded preview only when the requested box fits after
/// cropping dark padding and applying the camera's orientation once.
pub(crate) fn preview(
    data: &[u8],
    target: (usize, usize),
    stop: &(dyn Fn() -> bool + Sync),
) -> Option<Image> {
    let main = header(data)?;
    let child = member(main.exif?)?;
    let embedded = header(child)?;
    let (w, h) = embedded.stored;
    let turn = main.turn();
    let suitable = |w: usize, h: usize| {
        let (a, b) = if turn >= 5 { (h, w) } else { (w, h) };
        target.0 <= a * 5 / 4 + 1 && target.1 <= b * 5 / 4 + 1
    };
    if w > 1024 || h > 1024 || !suitable(w, h) || stop() {
        return None;
    }
    let img = if embedded.turn() == 1 {
        super::scaled(child, 1, stop)
    } else {
        super::stored(child, 1, stop)
    }
    .ok()?;
    let r = content(&img, main.stored.0 as f64 / main.stored.1 as f64)?;
    if !suitable(r.w, r.h) {
        return None;
    }
    if turn == 1 && r.w == w && r.h == h {
        return Some(img);
    }
    let mut out = Image::new(
        if turn >= 5 { r.h } else { r.w },
        if turn >= 5 { r.w } else { r.h },
        "JPEG",
    )
    .ok()?;
    for y in 0..r.h {
        if stop() {
            return None;
        }
        for x in 0..r.w {
            let a = if matches!(turn, 2 | 3 | 7 | 8) {
                r.w - 1 - x
            } else {
                x
            };
            let b = if matches!(turn, 3 | 4 | 6 | 7) {
                r.h - 1 - y
            } else {
                y
            };
            let pos = if turn >= 5 { a * r.h + b } else { b * r.w + a };
            out.pixels[pos] = img.pixels[(r.y + y) * w + r.x + x];
        }
    }
    Some(out)
}
