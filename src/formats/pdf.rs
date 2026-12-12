//! Bounded PDF text reading for ordinary page trees and content streams.
//! Unknown graphics operators are skipped. No external renderer, scripts,
//! attachments, or network resources are executed.
use super::{Kind, Reader, Section, inflate, rtf::ansi};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
};

pub const MAX_FILE: usize = 128 * 1024 * 1024;
const MAX_PAGES: usize = 2000;
const MAX_STREAM: usize = 64 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
pub struct Preview {
    pub width: f32,
    pub height: f32,
    pub ink: Vec<Ink>,
}
impl Default for Preview {
    fn default() -> Self {
        Self {
            width: 612.,
            height: 792.,
            ink: vec![],
        }
    }
}

fn white(b: u8) -> bool {
    b.is_ascii_whitespace() || b == 0
}
fn delimiter(b: u8) -> bool {
    white(b) || b"()<>[]{}/%".contains(&b)
}
fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    s.windows(needle.len()).position(|w| w == needle)
}
fn number<T: std::str::FromStr>(s: &[u8]) -> Option<T> {
    std::str::from_utf8(s).ok()?.parse().ok()
}

struct Lexer<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Lexer<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn next(&mut self) -> Option<&'a [u8]> {
        let b = self.bytes;
        loop {
            while self.at < b.len() && white(b[self.at]) {
                self.at += 1
            }
            if b.get(self.at) != Some(&b'%') {
                break;
            }
            while self.at < b.len() && !matches!(b[self.at], b'\n' | b'\r') {
                self.at += 1
            }
        }
        let start = self.at;
        let c = *b.get(self.at)?;
        self.at += 1;
        match c {
            b'(' => {
                let mut depth = 1usize;
                while self.at < b.len() && depth > 0 {
                    match b[self.at] {
                        b'\\' => self.at += usize::from(self.at + 1 < b.len()),
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    self.at += 1;
                }
            }
            b'<' if b.get(self.at) != Some(&b'<') => {
                while self.at < b.len() {
                    self.at += 1;
                    if b[self.at - 1] == b'>' {
                        break;
                    }
                }
            }
            b'<' | b'>' if b.get(self.at) == Some(&c) => self.at += 1,
            b'[' | b']' | b'>' | b')' | b'{' | b'}' => {}
            _ => {
                while self.at < b.len() && !delimiter(b[self.at]) {
                    self.at += 1
                }
            }
        }
        Some(&b[start..self.at])
    }
}

struct Object<'a> {
    dict: &'a [u8],
    stream: Option<&'a [u8]>,
}
impl<'a> Object<'a> {
    fn field(&self, key: &[u8]) -> Option<Lexer<'a>> {
        let mut lex = Lexer::new(self.dict);
        while let Some(k) = lex.next() {
            if k == key {
                return Some(lex);
            }
        }
        None
    }
    fn value(&self, key: &[u8]) -> Option<&'a [u8]> {
        self.field(key)?.next()
    }
    fn refs(&self, key: &[u8]) -> Vec<usize> {
        let Some(mut lex) = self.field(key) else {
            return vec![];
        };
        let mut refs = vec![];
        let mut array = false;
        while let Some(token) = lex.next() {
            if token == b"[" {
                array = true;
                continue;
            }
            if token == b"]" || refs.len() >= 16_384 {
                break;
            }
            let Some(n) = number(token) else { break };
            if lex.next().and_then(number::<usize>).is_none() || lex.next() != Some(b"R") {
                break;
            }
            refs.push(n);
            if !array {
                break;
            }
        }
        refs
    }

    fn content(&self, budget: &mut usize) -> Result<Cow<'a, [u8]>> {
        let Some(raw) = self.stream else {
            return Ok(Cow::Borrowed(&[]));
        };
        let max = (*budget).min(MAX_STREAM);
        if raw.len() > max {
            return Err("PDF stream limit");
        }
        let data = match self.value(b"/Filter") {
            None => Cow::Borrowed(raw),
            Some(b"/FlateDecode" | b"/Fl") => Cow::Owned(inflate::zlib(raw, max)?),
            Some(b"[") if self.field(b"/FlateDecode").is_some() => {
                Cow::Owned(inflate::zlib(raw, max)?)
            }
            _ => return Err("Unsupported PDF content filter"),
        };
        *budget -= data.len().max(raw.len());
        Ok(data)
    }
}

fn objects(bytes: &[u8]) -> Result<BTreeMap<usize, Object<'_>>> {
    let mut lex = Lexer::new(bytes);
    let mut object_map = BTreeMap::new();
    let mut previous = [None; 2];
    let mut tokens = 0;
    while let Some(word) = lex.next() {
        tokens += 1;
        if tokens > 4_000_000 || object_map.len() > 200_000 {
            return Err("PDF object limit");
        }
        if word == b"/Encrypt" {
            return Err("Encrypted PDF is unsupported");
        }
        if word != b"obj" || previous[0].is_none() || previous[1].is_none() {
            previous = [previous[1], number::<usize>(word)];
            continue;
        }
        let id = previous[0].unwrap();
        previous = [None, None];
        let start = lex.at;
        let mut obj = Object {
            dict: &[],
            stream: None,
        };
        while let Some(tok) = lex.next() {
            tokens += 1;
            if tokens > 4_000_000 {
                return Err("PDF object limit");
            }
            if tok == b"/Encrypt" {
                return Err("Encrypted PDF is unsupported");
            }
            if tok == b"stream" {
                obj.dict = &bytes[start..lex.at - tok.len()];
                if bytes.get(lex.at) == Some(&b'\r') {
                    lex.at += 1
                }
                if bytes.get(lex.at) == Some(&b'\n') {
                    lex.at += 1
                }
                let rest = &bytes[lex.at..];
                let direct = obj
                    .value(b"/Length")
                    .and_then(number::<usize>)
                    .filter(|&n| {
                        n <= rest.len()
                            && rest[n..]
                                .iter()
                                .copied()
                                .skip_while(|&v| white(v))
                                .take(9)
                                .eq(b"endstream".iter().copied())
                    });
                let len = direct
                    .or_else(|| find(rest, b"endstream"))
                    .ok_or("Unterminated PDF stream")?;
                obj.stream = Some(&rest[..len]);
                lex.at += len;
                let Some(end) = find(&bytes[lex.at..], b"endobj") else {
                    return Err("Missing PDF endobj");
                };
                lex.at += end + 6;
                break;
            }
            if tok == b"endobj" {
                obj.dict = &bytes[start..lex.at - tok.len()];
                break;
            }
        }
        object_map.insert(id, obj);
    }
    Ok(object_map)
}

fn string_bytes(token: &[u8]) -> Vec<u8> {
    if token.len() < 2 {
        return vec![];
    }
    let s = &token[1..token.len() - 1];
    let mut out = Vec::with_capacity(s.len());
    if token.starts_with(b"<") {
        let mut hi = None;
        for c in s.iter().filter_map(|&b| (b as char).to_digit(16)) {
            if let Some(h) = hi.take() {
                out.push((h << 4 | c) as u8)
            } else {
                hi = Some(c)
            }
        }
        if let Some(h) = hi {
            out.push((h << 4) as u8)
        }
    } else {
        let mut it = s.iter().copied().peekable();
        while let Some(c) = it.next() {
            if c != b'\\' {
                out.push(c);
                continue;
            }
            let Some(c) = it.next() else { break };
            out.push(match c {
                b'n' => 10,
                b'r' => 13,
                b'b' => 8,
                b'f' => 12,
                b't' => 9,
                b'\n' => continue,
                b'\r' => {
                    it.next_if_eq(&b'\n');
                    continue;
                }
                b'0'..=b'7' => {
                    let mut n = c - b'0';
                    for _ in 0..2 {
                        if let Some(x) = it.next_if(|b| (b'0'..=b'7').contains(b)) {
                            n = n.wrapping_mul(8) + (x - b'0')
                        }
                    }
                    n
                }
                _ => c,
            })
        }
    }
    out
}

fn decode(token: &[u8]) -> String {
    let raw = string_bytes(token);
    if let Some(bytes) = raw.strip_prefix(b"\xfe\xff") {
        char::decode_utf16(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_be_bytes([b[0], b[1]])),
        )
        .map(|c| c.unwrap_or('�'))
        .collect()
    } else {
        raw.into_iter().map(ansi).collect()
    }
}

fn line(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n')
    }
}

fn extract(data: &[u8], out: &mut String, page: &mut Preview, ops: &mut usize) -> Result<()> {
    let mut lex = Lexer::new(data);
    let mut in_text = false;
    let mut array = false;
    let mut args = Vec::<f32>::new();
    let (mut x, mut y, mut lead, mut font) = (0f32, 0f32, 12f32, 12f32);
    let mut pending = String::new();
    while let Some(tok) = lex.next() {
        *ops = ops.checked_sub(1).ok_or("PDF operation limit")?;
        if tok == b"BI" {
            let rest = &data[lex.at..];
            let Some(i) = rest
                .windows(4)
                .position(|s| white(s[0]) && s[1..3] == *b"EI" && white(s[3]))
            else {
                break;
            };
            lex.at += i + 4;
            continue;
        }
        if tok == b"BT" {
            x = 0.;
            y = 0.;
            in_text = true;
            pending.clear();
            args.clear();
            continue;
        }
        if !in_text {
            continue;
        }
        if out.len() + pending.len() > 8 * 1024 * 1024 || tok.len() > 8 * 1024 * 1024 {
            return Err("PDF text limit");
        }
        if tok[0] == b'(' || tok[0] == b'<' && tok.len() > 2 {
            pending.push_str(&decode(tok));
            continue;
        }
        if let Some(value) = number::<f32>(tok).filter(|n| n.is_finite()) {
            if array {
                if value < -180. && !pending.ends_with(' ') {
                    pending.push(' ')
                }
            } else if args.len() < 16 {
                args.push(value)
            }
            continue;
        }
        if tok.starts_with(b"/") {
            continue;
        }
        match tok {
            b"[" => array = true,
            b"]" => array = false,
            b"ET" => {
                in_text = false;
                line(out)
            }
            b"Tf" => {
                font = args.last().copied().unwrap_or(12.).abs().clamp(1., 300.);
            }
            b"TL" => lead = args.last().copied().unwrap_or(lead),
            b"Td" | b"TD" if args.len() >= 2 => {
                let (dx, dy) = (args[args.len() - 2], args[args.len() - 1]);
                x += dx;
                y += dy;
                if tok == b"TD" {
                    lead = -dy
                }
                if dy.abs() > font / 3. {
                    line(out)
                } else if dx > font && !out.ends_with([' ', '\n']) && !out.is_empty() {
                    out.push(' ')
                }
            }
            b"Tm" if args.len() >= 6 => {
                if (y - args[5]).abs() > font / 3. {
                    line(out)
                }
                x = args[4];
                y = args[5];
            }
            b"T*" => {
                line(out);
                y -= lead
            }
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                if matches!(tok, b"'" | b"\"") {
                    line(out);
                    y -= lead
                }
                let w = font * 0.5 * pending.chars().count() as f32;
                if page.ink.len() < 20_000 && !pending.trim().is_empty() {
                    page.ink.push(Ink {
                        x,
                        y,
                        width: w,
                        height: font,
                    });
                }
                x += w;
                out.push_str(&pending);
                pending.clear();
            }
            _ => {}
        }
        args.clear();
        if tok != b"]" && !array {
            pending.clear()
        }
    }
    Ok(())
}

pub fn read(bytes: &[u8]) -> Result<Reader> {
    if bytes.len() > MAX_FILE || find(&bytes[..bytes.len().min(1024)], b"%PDF-").is_none() {
        return Err("Not a supported PDF");
    }
    let objects = objects(bytes)?;
    let mut pages = Vec::new();
    let mut visited = HashSet::new();
    let mut stack = objects
        .values()
        .find(|o| o.value(b"/Type") == Some(b"/Catalog"))
        .map(|o| o.refs(b"/Pages"))
        .unwrap_or_default();
    while let Some(id) = stack.pop() {
        if pages.len() == MAX_PAGES || visited.len() > 100_000 {
            break;
        }
        if !visited.insert(id) {
            continue;
        }
        let Some(obj) = objects.get(&id) else {
            continue;
        };
        if obj.value(b"/Type") == Some(b"/Page") {
            pages.push(id)
        } else if stack.len() < 50_000 {
            stack.extend(obj.refs(b"/Kids").into_iter().rev())
        }
    }
    if pages.is_empty() {
        pages = objects
            .iter()
            .filter(|(_, o)| o.value(b"/Type") == Some(b"/Page"))
            .map(|(&i, _)| i)
            .take(MAX_PAGES)
            .collect();
    }
    if pages.is_empty() {
        return Err("No readable PDF page tree");
    }
    let mut budget = 128 * 1024 * 1024;
    let mut left = 16usize * 1024 * 1024;
    let mut ops = 8_000_000;
    let mut parts = Vec::new();
    let mut previews = Vec::new();
    for id in pages {
        let page = &objects[&id];
        let mut preview = Preview::default();
        if let Some(mut l) = page.field(b"/MediaBox")
            && l.next() == Some(b"[")
        {
            let v = (0..4)
                .filter_map(|_| number::<f32>(l.next()?))
                .collect::<Vec<_>>();
            if v.len() == 4 {
                let (w, h) = ((v[2] - v[0]).abs(), (v[3] - v[1]).abs());
                if (1.0..=100000.).contains(&w) && (1.0..=100000.).contains(&h) {
                    preview.width = w;
                    preview.height = h;
                }
            }
        }
        let mut text = String::new();
        for stream in page.refs(b"/Contents") {
            let Some(obj) = objects.get(&stream) else {
                continue;
            };
            let data = obj.content(&mut budget)?;
            extract(&data, &mut text, &mut preview, &mut ops)?;
        }
        left = left
            .checked_sub(text.len())
            .ok_or("PDF text exceeds 16 MiB")?;
        if text.trim().is_empty() {
            text = "[No extractable text on this page]".into()
        }
        parts.push(Section::text(&format!("Page {}", parts.len() + 1), &text));
        previews.push(preview);
    }
    let mut reader = Reader::new(Kind::Pdf, parts);
    reader.previews = previews;
    Ok(reader)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pdf_escapes_and_arrays() {
        let mut s = String::new();
        let mut p = Preview::default();
        let mut ops = 100;
        extract(
            br"BT /F1 12 Tf 10 40 Td [(one\040) 20 (two)] TJ T* <FEFF00410042> Tj ET",
            &mut s,
            &mut p,
            &mut ops,
        )
        .unwrap();
        assert_eq!(s, "one two\nAB\n");
        assert_eq!(p.ink.len(), 2);
        assert!(read(b"%PDF-1.7\ntrailer <</Encrypt 12 0 R>>").is_err());
    }
}
