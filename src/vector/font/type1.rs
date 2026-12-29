//! Adobe Type 1, binary or ASCII. Read dictionaries as data only. Decode
//! eexec and the individual charstrings, ignoring arbitrary procedures.
use super::{
    names::Encoding,
    program::{Dictionary, Pool, Program},
};
use crate::vector::Matrix;
use std::collections::HashMap;

pub(super) fn decrypt(bytes: &[u8], mut key: u16, skip: usize) -> Vec<u8> {
    bytes
        .iter()
        .map(|&byte| {
            let plain = byte ^ (key >> 8) as u8;
            key = key
                .wrapping_add(byte as u16)
                .wrapping_mul(52845)
                .wrapping_add(22719);
            plain
        })
        .skip(skip)
        .collect()
}
fn ascii(data: &[u8], lengths: Option<(usize, usize)>) -> Option<(Vec<u8>, Vec<u8>)> {
    let (header, raw) = if let Some(i) = data.windows(5).position(|p| p == b"eexec") {
        let mut bin = &data[i + 5..];
        while bin.first().is_some_and(|&b| b <= 32) {
            bin = &bin[1..]
        }
        (&data[..i], bin)
    } else {
        let (clear, encrypted) = lengths?;
        let (a, b) = data.split_at_checked(clear)?;
        (
            a,
            if encrypted > 0 {
                &b[..encrypted.min(b.len())]
            } else {
                b
            },
        )
    };
    if header.len() > 2 * 1024 * 1024 {
        return None;
    }
    if raw
        .get(..4)
        .is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit))
    {
        let mut bytes = Vec::new();
        let mut high = None;
        for &b in raw {
            if b <= 32 {
                continue;
            }
            let Some(digit) = (b as char).to_digit(16) else {
                break;
            };
            if let Some(a) = high.take() {
                bytes.push((a * 16 + digit) as u8)
            } else {
                high = Some(digit)
            }
        }
        Some((header.to_vec(), bytes))
    } else {
        Some((header.to_vec(), raw.to_vec()))
    }
}
fn sections(mut data: &[u8], lengths: Option<(usize, usize)>) -> Option<(Vec<u8>, Vec<u8>)> {
    if !data.starts_with(&[128]) {
        return ascii(data, lengths);
    }
    let (mut clear, mut binary) = (vec![], vec![]);
    for _ in 0..10000 {
        if !data.starts_with(&[128]) {
            break;
        }
        let kind = *data.get(1)?;
        if kind == 3 || kind == 1 && !binary.is_empty() {
            break;
        }
        let length = u32::from_le_bytes(data.get(2..6)?.try_into().ok()?) as usize;
        let (part, tail) = data.get(6..)?.split_at_checked(length)?;
        match kind {
            1 => clear.extend_from_slice(part),
            2 => binary.extend_from_slice(part),
            _ => return None,
        }
        data = tail;
    }
    if binary.is_empty() {
        ascii(&clear, None)
    } else {
        Some((clear, binary))
    }
}
fn delim(b: u8) -> bool {
    b <= 32 || b"()[]{}<>/%".contains(&b)
}
fn word<'a>(s: &mut &'a [u8]) -> Option<&'a [u8]> {
    while let Some((&b, rest)) = s.split_first() {
        if b <= 32 {
            *s = rest;
            continue;
        }
        if b == b'%' {
            *s = &rest[rest.iter().position(|b| matches!(b, b'\n' | b'\r'))?..];
            continue;
        }
        let mut n = 1;
        if b == b'(' {
            let mut depth = 1;
            while n < s.len() && depth > 0 {
                match s[n] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    b'\\' if n + 1 < s.len() => n += 1,
                    _ => (),
                }
                n += 1;
            }
        } else if b == b'/' || !delim(b) {
            n += rest.iter().position(|&c| delim(c)).unwrap_or(rest.len())
        }
        let (head, tail) = s.split_at(n);
        *s = tail;
        return Some(head);
    }
    None
}
fn number<T: std::str::FromStr>(s: &[u8]) -> Option<T> {
    if s.len() > 64 {
        return None;
    }
    std::str::from_utf8(s).ok()?.parse().ok()
}
fn label(s: &[u8]) -> String {
    let text = if let Some(t) = s.strip_prefix(b"(") {
        t.strip_suffix(b")").unwrap_or(t)
    } else {
        s.strip_prefix(b"/").unwrap_or(s)
    };
    String::from_utf8_lossy(&text[..text.len().min(512)]).into_owned()
}
fn header(mut clear: &[u8], p: &mut Program) -> (Matrix, bool, HashMap<u8, String>) {
    let mut matrix = Matrix::scale(0.001, 0.001);
    let mut standard = false;
    let mut codes = HashMap::new();
    let mut encoding = false;
    while let Some(key) = word(&mut clear) {
        match key {
            b"/FontName" => p.ps_name = label(word(&mut clear).unwrap_or_default()),
            b"/FamilyName" => p.family = label(word(&mut clear).unwrap_or_default()),
            b"/FullName" => p.full_name = label(word(&mut clear).unwrap_or_default()),
            b"/Weight" => p.style = label(word(&mut clear).unwrap_or_default()),
            b"/ItalicAngle" => {
                p.angle = word(&mut clear)
                    .and_then(number::<f32>)
                    .filter(|x| x.is_finite())
                    .unwrap_or_default()
            }
            b"/UnderlinePosition" => p.underline_pos = word(&mut clear).and_then(number),
            b"/UnderlineThickness" => p.underline_thickness = word(&mut clear).and_then(number),
            b"/FontBBox" => {
                let mut words = clear;
                if matches!(word(&mut words), Some(b"[" | b"{")) {
                    let nums: Vec<f32> = std::iter::from_fn(|| number(word(&mut words)?))
                        .take(4)
                        .collect();
                    if nums.iter().all(|v| v.is_finite()) {
                        p.bbox = nums.try_into().ok();
                    }
                }
            }
            b"/isFixedPitch" => p.fixed = word(&mut clear) == Some(b"true"),
            b"/FontMatrix" => {
                let mut words = clear;
                if matches!(word(&mut words), Some(b"[" | b"{")) {
                    let nums: Vec<f32> = std::iter::from_fn(|| number(word(&mut words)?))
                        .take(6)
                        .collect();
                    if let Ok(m) = nums.try_into() {
                        let m = Matrix::new(m);
                        if m.valid() && m.det().abs() > 1e-12 {
                            matrix = m
                        }
                    }
                }
            }
            b"/Encoding" => {
                encoding = true;
                standard = word(&mut clear) == Some(b"StandardEncoding")
            }
            b"dup" if encoding => {
                let mut rest = clear;
                if let Some(code) = word(&mut rest).and_then(number::<u8>)
                    && let Some(k) = word(&mut rest)
                    && k.starts_with(b"/")
                    && word(&mut rest) == Some(b"put")
                {
                    codes.insert(code, label(k));
                    clear = rest
                }
            }
            b"def" if encoding => encoding = false,
            _ => (),
        }
    }
    if p.family.is_empty() {
        p.family.clone_from(&p.ps_name)
    }
    let lower = p.ps_name.to_ascii_lowercase();
    p.italic |= lower.contains("italic") || lower.contains("oblique");
    (matrix, standard, codes)
}
fn readers(data: &[u8]) -> Vec<&[u8]> {
    let mut head = &data[..data.len().min(8192)];
    let mut list = vec![&b"RD"[..], &b"-|"[..]];
    while let Some(k) = word(&mut head) {
        let mut rest = head;
        if k.starts_with(b"/")
            && list.len() < 16
            && [
                b"{".as_slice(),
                b"string",
                b"currentfile",
                b"exch",
                b"readstring",
            ]
            .iter()
            .all(|s| word(&mut rest) == Some(*s))
        {
            list.push(&k[1..]);
        }
    }
    list
}
pub(super) fn parse(data: &[u8], lengths: Option<(usize, usize)>) -> Option<Program> {
    if data.len() > super::MAX_BYTES {
        return None;
    }
    let (clear, bytes) = sections(data, lengths)?;
    if clear.len() > 2 * 1024 * 1024 || bytes.len() > 16 * 1024 * 1024 {
        return None;
    }
    let private = decrypt(&bytes, 55665, 4);
    let mut p = Program {
        type1: true,
        ..Program::default()
    };
    let (matrix, standard, codes) = header(&clear, &mut p);
    let readers = readers(&private);
    let mut rest = &private[..];
    let mut in_glyphs = false;
    let (mut subrs, mut glyphs) = (Vec::new(), Vec::new());
    let mut len_iv = 4;
    let mut n = 0;
    while let Some(token) = word(&mut rest) {
        n += 1;
        if n > 2_000_000 {
            return None;
        }
        if token == b"/lenIV" {
            len_iv = number::<i32>(word(&mut rest)?).unwrap_or(4).clamp(-1, 32);
            continue;
        }
        if token == b"/CharStrings" {
            in_glyphs = true;
            continue;
        }
        if in_glyphs && token == b"end" && !glyphs.is_empty() {
            break;
        }
        let mut buf = rest;
        let subr = if !in_glyphs && token == b"dup" {
            word(&mut buf).and_then(number::<usize>)
        } else {
            None
        };
        if subr.is_none() && (!in_glyphs || !token.starts_with(b"/")) {
            continue;
        }
        let Some(len) = word(&mut buf).and_then(number::<usize>) else {
            continue;
        };
        if !readers.contains(&word(&mut buf)?) || *buf.first()? > 32 {
            continue;
        }
        let (raw, tail) = buf[1..].split_at_checked(len)?;
        rest = tail;
        let plain = if len_iv < 0 {
            raw.to_vec()
        } else {
            decrypt(raw, 4330, len_iv as usize)
        };
        if let Some(i) = subr {
            if i >= 65536 {
                return None;
            }
            if subrs.len() <= i {
                subrs.resize(i + 1, vec![])
            }
            subrs[i] = plain
        } else {
            if glyphs.len() >= 65536 {
                return None;
            }
            p.names.push(label(token));
            glyphs.push(plain)
        }
    }
    if glyphs.is_empty() {
        return None;
    }
    if let Some(i) = p.names.iter().position(|name| name == ".notdef") {
        p.names.swap(0, i);
        glyphs.swap(0, i)
    }
    p.dictionaries.push(Dictionary {
        matrix,
        local: Pool::Owned(subrs),
        ..Default::default()
    });
    p.glyphs = Pool::Owned(glyphs);
    if standard {
        p.set_encoding(Encoding::Standard)
    }
    let ids: HashMap<_, _> = p
        .names
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    for (c, k) in codes {
        if let Some(&i) = ids.get(k.as_str()) {
            p.builtin.insert(c, i);
        }
    }
    Some(p)
}
