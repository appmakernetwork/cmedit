//! Bounded PDF text reading for ordinary page trees and content streams.
//! Unknown graphics operators are skipped. No external renderer, scripts,
//! attachments, or network resources are executed.
mod color;
#[cfg(test)]
pub(crate) use color::original_pdf_color;
mod engine;
#[cfg(test)]
pub(crate) use engine::{
    original_intervals, original_pdf_codes, original_pdf_images, original_pdf_render,
};
mod fax;
#[cfg(test)]
pub(crate) use fax::original_pdf_fax;
mod function;
#[cfg(test)]
pub(crate) use function::original_pdf_functions;
mod object;
mod stream;
use super::Reader;
pub use object::Pdf;

#[derive(Clone, Copy)]
pub struct RenderOptions {
    pub annotations: bool,
    pub bundled_fonts: bool,
}
impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            annotations: true,
            bundled_fonts: true,
        }
    }
}
use std::{collections::BTreeMap, sync::Arc};

pub const MAX_FILE: usize = 128 * 1024 * 1024;
const MAX_PAGES: usize = 2000;
const ENCRYPTED: &str = "encrypted PDF — this view cannot decrypt it";
const MAX_STREAM: usize = 64 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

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
}

fn objects<'a>(bytes: &'a [u8], stop: &dyn Fn() -> bool) -> Result<BTreeMap<usize, Object<'a>>> {
    let mut lex = Lexer::new(bytes);
    let mut object_map = BTreeMap::new();
    let mut previous = [None; 2];
    let mut tokens = 0;
    while let Some(word) = lex.next() {
        tokens += 1;
        if tokens % 4096 == 1 && stop() {
            return Err("Cancelled");
        }
        if tokens > 4_000_000 || object_map.len() > 200_000 {
            return Err("PDF object limit");
        }
        if word == b"/Encrypt" {
            return Err(ENCRYPTED);
        }
        if word != b"obj" || previous[0].is_none() || previous[1].is_none() {
            previous = [previous[1], number::<usize>(word)];
            continue;
        }
        let id = previous[0].unwrap();
        previous = [None, None];
        let start = lex.at;
        let mut obj = Object {
            dict: &bytes[start..start],
            stream: None,
        };
        while let Some(tok) = lex.next() {
            tokens += 1;
            if tokens % 4096 == 1 && stop() {
                return Err("Cancelled");
            }
            if tokens > 4_000_000 {
                return Err("PDF object limit");
            }
            if tok == b"/Encrypt" {
                return Err(ENCRYPTED);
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

pub(crate) fn sniff(bytes: &[u8]) -> bool {
    find(&bytes[..bytes.len().min(1024)], b"%PDF-").is_some()
}

pub fn read(bytes: &[u8]) -> Result<Reader> {
    if bytes.len() > MAX_FILE {
        return Err("PDF exceeds 128 MiB");
    }
    read_owned(bytes.to_vec(), &|| false)
}
pub fn read_owned(bytes: Vec<u8>, stop: &dyn Fn() -> bool) -> Result<Reader> {
    let file = Arc::new(Pdf::open_checked(bytes, stop)?);
    let mut reader = file.reading(stop)?;
    reader.pages = Some(file);
    Ok(reader)
}

#[cfg(test)]
#[path = "../../tests/original/pdf.rs"]
pub(crate) mod original_pdf;

#[cfg(test)]
#[path = "../../tests/original/pdf_objects.rs"]
pub(crate) mod original_pdf_objects;

#[cfg(test)]
#[path = "../../tests/original/pdf_select.rs"]
pub(crate) mod original_pdf_select;
