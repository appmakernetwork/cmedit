//! List a ZIP without reading the payload. Only named members requested by a
//! document reader are expanded. Member names never become filesystem paths.
mod listing;
use super::inflate;
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom},
};

pub type Result<T> = std::result::Result<T, &'static str>;
const MEMBER_LIMIT: usize = 16 * 1024 * 1024;
const TOTAL_LIMIT: usize = 128 * 1024 * 1024;
const CENTRAL_LIMIT: usize = 64 * 1024 * 1024;

fn read<const N: usize>(s: &[u8], off: usize) -> Result<[u8; N]> {
    s.get(off..off + N)
        .and_then(|v| v.try_into().ok())
        .ok_or("Truncated ZIP field")
}
fn short(s: &[u8], off: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(read(s, off)?))
}
fn word(s: &[u8], off: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(read(s, off)?))
}
fn long(s: &[u8], off: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(read(s, off)?))
}
fn at(r: &mut (impl Read + Seek), offset: u64, n: usize) -> Result<Vec<u8>> {
    let mut data = vec![0; n];
    r.seek(SeekFrom::Start(offset))
        .map_err(|_| "Invalid ZIP offset")?;
    r.read_exact(&mut data).map_err(|_| "Truncated ZIP data")?;
    Ok(data)
}

#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub compressed: u64,
    pub encrypted: bool,
    pub method: u16,
    pub directory: bool,
    modified: u32,
    offset: u64,
    crc: u32,
}

pub(crate) const UNVERIFIED: &str = "Unverified ZIP content — checksums missing";
pub struct Archive<R> {
    input: R,
    missing_crcs: bool,
    unverified: bool,
    pub entries: Vec<Entry>,
    index: HashMap<String, usize>,
    pub comment: String,
    remaining: usize,
    central: u64,
    len: u64,
}

pub(crate) fn magic(head: &[u8]) -> bool {
    matches!(
        head,
        [b'P', b'K', 3, 4, ..] | [b'P', b'K', 5, 6, ..] | [b'P', b'K', 7, 8, ..]
    )
}

impl<R: Read + Seek> Archive<R> {
    pub fn open(input: R) -> Result<Self> {
        Self::open_checked(input, &|| false)
    }
    pub(crate) fn open_checked(mut input: R, stop: &dyn Fn() -> bool) -> Result<Self> {
        let len = input
            .seek(SeekFrom::End(0))
            .map_err(|_| "ZIP seek failed")?;
        let start = len.saturating_sub(128 * 1024);
        let tail = at(&mut input, start, (len - start) as usize)?;
        // Prefer an exact record. Some writers append bytes after the
        // comment. A recovered record must still have a complete comment
        // and pass all the central-directory bounds below.
        let end = [true, false]
            .into_iter()
            .find_map(|exact| {
                (0..tail.len().saturating_sub(21)).rev().find(|&i| {
                    tail[i..].starts_with(b"PK\x05\x06")
                        && short(&tail, i + 20).is_ok_and(|n| {
                            let end = i + 22 + n as usize;
                            end == tail.len() || !exact && end < tail.len()
                        })
                })
            })
            .ok_or("No ZIP directory")?;
        let e = &tail[end..];
        if short(e, 4)? != 0 || short(e, 6)? != 0 {
            return Err("Multi-disk ZIP unsupported");
        }
        let comment = String::from_utf8_lossy(&e[22..22 + short(e, 20)? as usize])
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        let (count, size, central, adjust) =
            if end >= 20 && tail[end - 20..].starts_with(b"PK\x06\x07") {
                let pos = long(&tail, end - 12)?;
                let record = at(&mut input, pos, 56)?;
                if !record.starts_with(b"PK\x06\x06")
                    || word(&record, 16)? != 0
                    || word(&record, 20)? != 0
                {
                    return Err("Bad ZIP64 end record");
                }
                (
                    long(&record, 32)?,
                    long(&record, 40)?,
                    long(&record, 48)?,
                    0,
                )
            } else {
                let size = word(e, 12)? as u64;
                let off = word(e, 16)? as u64;
                let central = (start + end as u64)
                    .checked_sub(size)
                    .ok_or("Bad central directory")?;
                (
                    short(e, 10)? as u64,
                    size,
                    central,
                    central.checked_sub(off).ok_or("Bad ZIP offset")?,
                )
            };
        if size > CENTRAL_LIMIT as u64
            || count > 200_000
            || central.checked_add(size).is_none_or(|end| end > len)
        {
            return Err("ZIP directory outside limits");
        }
        let data = at(&mut input, central, size as usize)?;
        let mut entries = Vec::new();
        let mut index = HashMap::new();
        let mut pos = 0;
        for i in 0..count as usize {
            if i.is_multiple_of(1024) && stop() {
                return Err("Reading cancelled");
            }
            let h = data.get(pos..).ok_or("Truncated directory entry")?;
            if !h.starts_with(b"PK\x01\x02") {
                return Err("Invalid directory entry");
            }
            let flags = short(h, 8)?;
            let n = short(h, 28)? as usize;
            let ex = short(h, 30)? as usize;
            let comment_len = short(h, 32)? as usize;
            let size = word(h, 24)?;
            let packed = word(h, 20)?;
            let offset = word(h, 42)?;
            let name = h.get(46..46 + n).ok_or("Truncated filename")?;
            let name = if flags & 0x800 != 0 || name.is_ascii() {
                String::from_utf8_lossy(name).into_owned()
            } else {
                cp437(name)
            };
            let mut extras = h.get(46 + n..46 + n + ex).ok_or("Truncated ZIP extras")?;
            let mut wide = &[][..];
            while extras.len() >= 4 {
                let id = short(extras, 0)?;
                let end = 4 + short(extras, 2)? as usize;
                let body = extras.get(4..end).ok_or("Invalid ZIP extras")?;
                if id == 1 {
                    wide = body;
                    break;
                }
                extras = &extras[end..];
            }
            let mut promote = |k: u32| -> Result<u64> {
                if k != u32::MAX {
                    return Ok(k as u64);
                }
                let n = long(wide, 0)?;
                wide = &wide[8..];
                Ok(n)
            };
            let size = promote(size)?;
            let compressed = promote(packed)?;
            let offset = promote(offset)?
                .checked_add(adjust)
                .ok_or("Bad local offset")?;
            index.entry(name.clone()).or_insert(i);
            entries.push(Entry {
                directory: name.ends_with('/') || size == 0 && word(h, 38)? & 0x10 != 0,
                modified: word(h, 12)?,
                name,
                size,
                compressed,
                offset,
                crc: word(h, 16)?,
                method: short(h, 10)?,
                encrypted: flags & 1 != 0,
            });
            pos += 46 + n + ex + comment_len;
            if pos > data.len() {
                return Err("Truncated directory");
            }
        }
        Ok(Self {
            input,
            missing_crcs: false,
            unverified: false,
            entries,
            index,
            comment,
            remaining: TOTAL_LIMIT,
            central,
            len,
        })
    }
    /// Read-only recovery for producers that omit every CRC. A supplied
    /// checksum, a partially checksummed archive, or a descriptor with
    /// an unfinished local header is never treated as a missing checksum.
    /// `open` alone always verifies every member, including CRC zero.
    pub fn for_view(mut self) -> Self {
        self.missing_crcs = self.entries.iter().all(|e| e.crc == 0);
        self
    }
    pub fn unverified(&self) -> bool {
        self.unverified
    }

    pub fn has(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }
    pub fn member(&mut self, name: &str) -> Result<Vec<u8>> {
        let entry = &self.entries[*self.index.get(name).ok_or("Missing archive member")?];
        if entry.encrypted {
            return Err("Encrypted archive member");
        }
        if entry.size > MEMBER_LIMIT as u64 || entry.compressed > MEMBER_LIMIT as u64 {
            return Err("ZIP member exceeds 16 MiB");
        }
        let size = entry.size as usize;
        let compressed = entry.compressed as usize;
        self.remaining = self
            .remaining
            .checked_sub(size.max(compressed))
            .ok_or("Archive expansion limit exceeded")?;
        let header = at(&mut self.input, entry.offset, 30)?;
        if !header.starts_with(b"PK\x03\x04")
            || short(&header, 6)? & 1 != 0
            || short(&header, 8)? != entry.method
        {
            return Err("Invalid local ZIP header");
        }
        let offset = entry
            .offset
            .checked_add(30 + short(&header, 26)? as u64 + short(&header, 28)? as u64)
            .ok_or("Invalid data offset")?;
        if offset
            .checked_add(entry.compressed)
            .is_none_or(|v| v > self.central)
        {
            return Err("Member overlaps central directory");
        }
        let raw = at(&mut self.input, offset, compressed)?;
        let decoded = match entry.method {
            0 => raw,
            8 => inflate::raw(&raw, size)?,
            14 => return Err("Unsupported ZIP compression (LZMA)"),
            _ => return Err("Unsupported ZIP compression"),
        };
        if decoded.len() != size {
            return Err("ZIP member length mismatch");
        }
        if inflate::crc32(&decoded) != entry.crc {
            if !self.missing_crcs
                || word(&header, 14)? != 0
                || short(&header, 6)? & 8 != 0
                || word(&header, 18)? as usize != compressed
            {
                return Err("ZIP member checksum mismatch");
            }
            self.unverified = true;
        }
        Ok(decoded)
    }

    pub fn text(&mut self, name: &str) -> Result<String> {
        member_text(self.member(name)?)
    }
    pub fn listing(&self) -> String {
        self.listing_named("ZIP", &|| false)
            .expect("uninterruptible listing")
    }
    pub(crate) fn listing_named(&self, name: &str, stop: &dyn Fn() -> bool) -> Result<String> {
        listing::render(name, self.len, &self.entries, &self.comment, stop)
    }
}

/// XML in an office package can carry a UTF-16 byte order mark. Check
/// the converted size as well as the inflated size before retaining it.
pub(crate) fn member_text(mut bytes: Vec<u8>) -> Result<String> {
    let little = bytes.starts_with(&[255, 254]);
    if little || bytes.starts_with(&[254, 255]) {
        let (pairs, tail) = bytes[2..].as_chunks::<2>();
        if !tail.is_empty() {
            return Err("Truncated UTF-16 archive member");
        }
        let words = pairs.iter().map(|p| {
            if little {
                u16::from_le_bytes(*p)
            } else {
                u16::from_be_bytes(*p)
            }
        });
        let mut text = String::with_capacity(pairs.len());
        for value in char::decode_utf16(words) {
            let ch = value.map_err(|_| "Invalid UTF-16 archive member")?;
            if text.len() + ch.len_utf8() > MEMBER_LIMIT {
                return Err("Decoded archive member exceeds 16 MiB");
            }
            text.push(ch);
        }
        return Ok(text);
    }
    if bytes.starts_with(b"\xef\xbb\xbf") {
        bytes.drain(..3);
    }
    String::from_utf8(bytes).map_err(|_| "Archive member is not UTF-8")
}

fn unescape(name: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(name.len());
    let mut src = name.bytes();
    while let Some(c) = src.next() {
        if c == b'%' {
            let a = (src.next()? as char).to_digit(16)?;
            let b = (src.next()? as char).to_digit(16)?;
            let v = (16 * a + b) as u8;
            if matches!(v, b'/' | b'\\' | 0..=31) {
                return None;
            }
            bytes.push(v)
        } else {
            bytes.push(c)
        }
    }
    String::from_utf8(bytes).ok()
}
pub(crate) fn member_path(base: &str, target: &str) -> Option<String> {
    let raw = target.split('#').next()?;
    if raw.is_empty() || raw.len() > 4096 || raw.starts_with("//") {
        return None;
    }
    let s = unescape(raw)?;
    if s.contains([':', '\\', '?', '\0']) {
        return None;
    }
    let mut path = vec![];
    if !s.starts_with('/')
        && let Some((parent, _)) = base.rsplit_once('/')
    {
        path.extend(parent.split('/'))
    }
    for part in s.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                path.pop()?;
            }
            _ => path.push(part),
        }
    }
    (!path.is_empty()).then(|| path.join("/"))
}
fn cp437(name: &[u8]) -> String {
    const HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■ ";
    static CHARS: std::sync::LazyLock<Vec<char>> =
        std::sync::LazyLock::new(|| HIGH.chars().collect());
    name.iter()
        .map(|&b| {
            if b < 128 {
                b as char
            } else {
                CHARS[b as usize - 128]
            }
        })
        .collect()
}

#[cfg(test)]
mod text_tests {
    use super::*;
    #[test]
    fn archive_xml_text_honours_bom_and_rejects_invalid_surrogates() {
        let s = "<t>🍒語</t>";
        assert_eq!(member_text(format!("\u{feff}{s}").into_bytes()).unwrap(), s);
        for convert in [u16::to_le_bytes, u16::to_be_bytes] {
            let bytes = format!("\u{feff}{s}")
                .encode_utf16()
                .flat_map(convert)
                .collect();
            assert_eq!(member_text(bytes).unwrap(), s);
        }
        for bytes in [
            vec![255, 254, 0],
            vec![0xfe, 0xff, 0xd8, 0x10],
            vec![0xff, 0xfe, 0x10, 0xdc],
        ] {
            assert!(member_text(bytes).is_err());
        }
        assert_eq!(
            member_path("OPS/package.opf", "text/%C3%A9%201.xhtml#section").as_deref(),
            Some("OPS/text/é 1.xhtml")
        );
        for raw in [
            "%2froot",
            "../../escape",
            "https://elsewhere",
            "//elsewhere",
            "%5c",
            "%00",
        ] {
            assert!(member_path("OPS/package.opf", raw).is_none());
        }
    }
}

#[cfg(test)]
#[path = "../../tests/original/archive.rs"]
pub(crate) mod original_archive;
