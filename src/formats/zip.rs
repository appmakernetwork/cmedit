//! List a ZIP without reading the payload. Only named members requested by a
//! document reader are expanded. Member names never become filesystem paths.
mod listing;
use super::inflate;
use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    sync::OnceLock,
};

pub type Result<T> = std::result::Result<T, &'static str>;
const MEMORY: &str = "Not enough memory for the ZIP directory";
const MEMBER_LIMIT: usize = 16 * 1024 * 1024;
const TOTAL_LIMIT: usize = 128 * 1024 * 1024;
const CENTRAL_LIMIT: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: u64 = 200_000;
const LINEAR_LOOKUP_LIMIT: usize = 16;
const CD_STACK_BUF: usize = 8192;
const CD_STREAM_BUF: usize = 64 * 1024;
const EOCD_FAST_TAIL: usize = 4096;
const MEMBER_INLINE_LIMIT: usize = 32 * 1024;
const SCRATCH_RETAIN_LIMIT: usize = 32 * 1024;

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
fn read_exact_at(r: &mut (impl Read + Seek), offset: u64, dst: &mut [u8]) -> Result<()> {
    r.seek(SeekFrom::Start(offset))
        .map_err(|_| "Invalid ZIP offset")?;
    r.read_exact(dst).map_err(|_| "Truncated ZIP data")
}
fn at(r: &mut (impl Read + Seek), offset: u64, n: usize) -> Result<Vec<u8>> {
    let mut data = vec![0; n];
    read_exact_at(r, offset, &mut data)?;
    Ok(data)
}

/// Compact open-addressed name-to-entry-index table. Stores only `u32` indices
/// into `Archive::entries`, avoiding per-entry `String` clones while keeping
/// per-archive random hashing against untrusted hash collisions.
struct NameIndex {
    hasher: RandomState,
    slots: Vec<u32>,
}

impl NameIndex {
    fn build(entries: &[Entry]) -> Self {
        let hasher = RandomState::new();
        if entries.is_empty() {
            return Self {
                hasher,
                slots: Vec::new(),
            };
        }
        let cap = entries.len().saturating_mul(2).next_power_of_two().max(8);
        let mask = cap - 1;
        let mut slots = vec![u32::MAX; cap];
        for (i, entry) in entries.iter().enumerate() {
            let mut pos = (hasher.hash_one(entry.name.as_str()) as usize) & mask;
            loop {
                let cur = slots[pos];
                if cur == u32::MAX {
                    slots[pos] = i as u32;
                    break;
                }
                if entries[cur as usize].name == entry.name {
                    break;
                }
                pos = (pos + 1) & mask;
            }
        }
        Self { hasher, slots }
    }

    fn get(&self, entries: &[Entry], name: &str) -> Option<usize> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut pos = (self.hasher.hash_one(name) as usize) & mask;
        loop {
            let cur = self.slots[pos];
            if cur == u32::MAX {
                return None;
            }
            if entries[cur as usize].name == name {
                return Some(cur as usize);
            }
            pos = (pos + 1) & mask;
        }
    }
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
    index: OnceLock<NameIndex>,
    pub comment: String,
    remaining: usize,
    central: u64,
    len: u64,
    scratch: Vec<u8>,
}

pub(crate) fn magic(head: &[u8]) -> bool {
    matches!(
        head,
        [b'P', b'K', 3, 4, ..] | [b'P', b'K', 5, 6, ..] | [b'P', b'K', 7, 8, ..]
    )
}

fn find_eocd(tail: &[u8], allow_trailing: bool) -> Option<usize> {
    let modes: &[bool] = if allow_trailing {
        &[true, false]
    } else {
        &[true]
    };
    modes.iter().copied().find_map(|exact| {
        (0..tail.len().saturating_sub(21)).rev().find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06")
                && short(tail, i + 20).is_ok_and(|n| {
                    let end = i + 22 + n as usize;
                    end == tail.len() || !exact && end < tail.len()
                })
        })
    })
}

#[inline]
fn le_u16(b: &[u8; 46], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
#[inline]
fn le_u32(b: &[u8; 46], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn decode_name(raw: &[u8], utf8: bool) -> Result<String> {
    if !utf8 && !raw.is_ascii() {
        return cp437(raw);
    }
    let Ok(s) = std::str::from_utf8(raw) else {
        return crate::encoding::try_lossy(raw).map_err(|_| MEMORY);
    };
    let mut name = String::new();
    name.try_reserve_exact(raw.len()).map_err(|_| MEMORY)?;
    name.push_str(s);
    Ok(name)
}

fn parse_cd_entry(
    header: &[u8; 46],
    name_bytes: &[u8],
    mut extras: &[u8],
    adjust: u64,
) -> Result<Entry> {
    let flags = le_u16(header, 8);
    let size = le_u32(header, 24);
    let packed = le_u32(header, 20);
    let offset = le_u32(header, 42);
    let name = decode_name(name_bytes, flags & 0x800 != 0)?;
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
    Ok(Entry {
        directory: name.ends_with('/') || size == 0 && le_u32(header, 38) & 0x10 != 0,
        modified: le_u32(header, 12),
        name,
        size,
        compressed,
        offset,
        crc: le_u32(header, 16),
        method: le_u16(header, 10),
        encrypted: flags & 1 != 0,
    })
}

fn parse_cd_slice(
    data: &[u8],
    count: usize,
    adjust: u64,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    entries.try_reserve_exact(count).map_err(|_| MEMORY)?;
    let mut pos = 0usize;
    for i in 0..count {
        if i.is_multiple_of(1024) && stop() {
            return Err("Reading cancelled");
        }
        let h = data.get(pos..).ok_or("Truncated directory entry")?;
        let header = h.first_chunk::<46>().ok_or("Truncated ZIP field")?;
        if !header.starts_with(b"PK\x01\x02") {
            return Err("Invalid directory entry");
        }
        let n = le_u16(header, 28) as usize;
        let ex = le_u16(header, 30) as usize;
        let comment_len = le_u16(header, 32) as usize;
        let name_end = 46 + n;
        let extras_end = name_end + ex;
        let record_len = extras_end + comment_len;
        let next = pos.checked_add(record_len).ok_or("Truncated directory")?;
        if next > data.len() {
            return Err("Truncated directory");
        }
        let entry = parse_cd_entry(header, &h[46..name_end], &h[name_end..extras_end], adjust)?;
        entries.push(entry);
        pos = next;
    }
    Ok(entries)
}

fn parse_cd_stream<R: Read>(
    reader: R,
    size: usize,
    count: usize,
    adjust: u64,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Entry>> {
    let mut buf = BufReader::with_capacity(size.min(CD_STREAM_BUF), reader.take(size as u64));
    let mut entries = Vec::new();
    entries.try_reserve_exact(count).map_err(|_| MEMORY)?;
    let mut consumed = 0usize;
    let mut scratch = Vec::new();
    for i in 0..count {
        if i.is_multiple_of(1024) && stop() {
            return Err("Reading cancelled");
        }
        let avail = buf.fill_buf().map_err(|_| "Truncated directory entry")?;
        if let Some(header) = avail.first_chunk::<46>() {
            if !header.starts_with(b"PK\x01\x02") {
                return Err("Invalid directory entry");
            }
            let n = le_u16(header, 28) as usize;
            let ex = le_u16(header, 30) as usize;
            let comment_len = le_u16(header, 32) as usize;
            let record_len = 46 + n + ex + comment_len;
            if consumed
                .checked_add(record_len)
                .is_none_or(|end| end > size)
            {
                return Err("Truncated directory");
            }
            if avail.len() >= record_len {
                let entry = parse_cd_entry(
                    header,
                    &avail[46..46 + n],
                    &avail[46 + n..46 + n + ex],
                    adjust,
                )?;
                entries.push(entry);
                buf.consume(record_len);
                consumed += record_len;
                continue;
            }
        }
        let mut header = [0u8; 46];
        buf.read_exact(&mut header)
            .map_err(|_| "Truncated directory entry")?;
        if !header.starts_with(b"PK\x01\x02") {
            return Err("Invalid directory entry");
        }
        let n = le_u16(&header, 28) as usize;
        let ex = le_u16(&header, 30) as usize;
        let comment_len = le_u16(&header, 32) as usize;
        let record_len = 46 + n + ex + comment_len;
        if consumed
            .checked_add(record_len)
            .is_none_or(|end| end > size)
        {
            return Err("Truncated directory");
        }
        scratch
            .try_reserve_exact((n + ex).saturating_sub(scratch.len()))
            .map_err(|_| MEMORY)?;
        scratch.resize(n + ex, 0);
        buf.read_exact(&mut scratch)
            .map_err(|_| "Truncated directory")?;
        let mut skip = comment_len;
        while skip > 0 {
            let chunk = buf.fill_buf().map_err(|_| "Truncated directory")?;
            if chunk.is_empty() {
                return Err("Truncated directory");
            }
            let take = chunk.len().min(skip);
            buf.consume(take);
            skip -= take;
        }
        let entry = parse_cd_entry(&header, &scratch[..n], &scratch[n..], adjust)?;
        entries.push(entry);
        consumed += record_len;
    }
    Ok(entries)
}

impl<R: Read + Seek> Archive<R> {
    pub fn open(input: R) -> Result<Self> {
        Self::open_checked(input, &|| false)
    }
    pub(crate) fn open_checked(mut input: R, stop: &dyn Fn() -> bool) -> Result<Self> {
        let len = input
            .seek(SeekFrom::End(0))
            .map_err(|_| "ZIP seek failed")?;
        // Fast path: most archives place an exact EOCD (and optional ZIP64
        // locator) inside the last 4 KiB. Fall back to 128 KiB for long
        // comments or trailing bytes after the EOCD.
        let fast_start = len.saturating_sub(EOCD_FAST_TAIL as u64);
        let fast_len = (len - fast_start) as usize;
        let mut fast_buf = [0u8; EOCD_FAST_TAIL];
        read_exact_at(&mut input, fast_start, &mut fast_buf[..fast_len])?;
        let fast_end =
            find_eocd(&fast_buf[..fast_len], false).filter(|&end| end >= 20 || fast_start == 0);
        let fallback_tail;
        let (start, tail, end) = if let Some(end) = fast_end {
            (fast_start, &fast_buf[..fast_len], end)
        } else {
            let start = len.saturating_sub(128 * 1024);
            fallback_tail = at(&mut input, start, (len - start) as usize)?;
            let end = find_eocd(&fallback_tail, true).ok_or("No ZIP directory")?;
            (start, fallback_tail.as_slice(), end)
        };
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
                if word(tail, end - 16)? != 0 || word(tail, end - 4)? > 1 {
                    return Err("Multi-disk ZIP unsupported");
                }
                let pos = long(tail, end - 12)?;
                let mut record = [0u8; 56];
                read_exact_at(&mut input, pos, &mut record)?;
                if !record.starts_with(b"PK\x06\x06")
                    || long(&record, 4)? < 44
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
            || count > MAX_ENTRIES
            || central.checked_add(size).is_none_or(|end| end > len)
        {
            return Err("ZIP directory outside limits");
        }
        if count > size / 46 {
            return Err("Truncated directory");
        }
        let count = count as usize;
        let size = size as usize;
        let entries = if count == 0 {
            Vec::new()
        } else if size <= CD_STACK_BUF {
            let mut buf = [0u8; CD_STACK_BUF];
            read_exact_at(&mut input, central, &mut buf[..size])?;
            parse_cd_slice(&buf[..size], count, adjust, stop)?
        } else {
            input
                .seek(SeekFrom::Start(central))
                .map_err(|_| "Invalid ZIP offset")?;
            parse_cd_stream(&mut input, size, count, adjust, stop)?
        };
        Ok(Self {
            input,
            missing_crcs: false,
            unverified: false,
            entries,
            index: OnceLock::new(),
            comment,
            remaining: TOTAL_LIMIT,
            central,
            len,
            scratch: Vec::new(),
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

    pub(crate) fn lookup(&self, name: &str) -> Option<usize> {
        if self.entries.len() <= LINEAR_LOOKUP_LIMIT {
            self.entries.iter().position(|e| e.name == name)
        } else {
            self.index
                .get_or_init(|| NameIndex::build(&self.entries))
                .get(&self.entries, name)
        }
    }
    pub(crate) fn entry(&self, name: &str) -> Option<&Entry> {
        self.lookup(name).map(|i| &self.entries[i])
    }
    /// Check membership without forcing index construction on large archives
    /// when a caller only probes a handful of well-known marker paths.
    pub(crate) fn scan_has(&self, name: &str) -> bool {
        if let Some(index) = self.index.get() {
            index.get(&self.entries, name).is_some()
        } else {
            let n = name.len();
            self.entries
                .iter()
                .any(|e| e.name.len() == n && e.name == name)
        }
    }
    pub fn has(&self, name: &str) -> bool {
        self.lookup(name).is_some()
    }
    pub fn member(&mut self, name: &str) -> Result<Vec<u8>> {
        let idx = self.lookup(name).ok_or("Missing archive member")?;
        let entry = &self.entries[idx];
        if entry.encrypted {
            return Err("Encrypted archive member");
        }
        match entry.method {
            0 | 8 => {}
            14 => return Err("Unsupported ZIP compression (LZMA)"),
            _ => return Err("Unsupported ZIP compression"),
        }
        if entry.size > MEMBER_LIMIT as u64 || entry.compressed > MEMBER_LIMIT as u64 {
            return Err("ZIP member exceeds 16 MiB");
        }
        if entry.method == 0 && entry.size != entry.compressed {
            return Err("ZIP member length mismatch");
        }
        let size = entry.size as usize;
        let compressed = entry.compressed as usize;
        let method = entry.method;
        let entry_offset = entry.offset;
        let entry_crc = entry.crc;
        let name_hint = entry.name.len();
        self.remaining = self
            .remaining
            .checked_sub(size.max(compressed))
            .ok_or("Archive expansion limit exceeded")?;
        if entry_offset
            .checked_add(30)
            .is_none_or(|end| end > self.central)
        {
            return Err("Member overlaps central directory");
        }
        let mut header = [0u8; 30];
        let decoded = if method == 8 && compressed <= MEMBER_INLINE_LIMIT {
            // Single-read fast path: fetch the local header, filename, small
            // extra field and compressed payload in one seek+read.
            // Clamp in u64 so a >4 GiB gap cannot truncate below 30 on 32-bit.
            let max_avail = usize::try_from(self.central - entry_offset).unwrap_or(usize::MAX);
            let probe = 30usize
                .saturating_add(name_hint)
                .saturating_add(64)
                .saturating_add(compressed)
                .min(max_avail);
            self.scratch.resize(probe, 0);
            read_exact_at(&mut self.input, entry_offset, &mut self.scratch)?;
            header.copy_from_slice(&self.scratch[..30]);
            if !header.starts_with(b"PK\x03\x04")
                || short(&header, 6)? & 1 != 0
                || short(&header, 8)? != method
            {
                return Err("Invalid local ZIP header");
            }
            let rel = 30usize + short(&header, 26)? as usize + short(&header, 28)? as usize;
            let offset = entry_offset
                .checked_add(rel as u64)
                .ok_or("Invalid data offset")?;
            if offset
                .checked_add(compressed as u64)
                .is_none_or(|v| v > self.central)
            {
                return Err("Member overlaps central directory");
            }
            let data_end = rel.saturating_add(compressed);
            if data_end <= self.scratch.len() {
                inflate::raw(&self.scratch[rel..data_end], size)?
            } else {
                self.scratch.resize(compressed, 0);
                read_exact_at(&mut self.input, offset, &mut self.scratch)?;
                inflate::raw(&self.scratch, size)?
            }
        } else {
            read_exact_at(&mut self.input, entry_offset, &mut header)?;
            if !header.starts_with(b"PK\x03\x04")
                || short(&header, 6)? & 1 != 0
                || short(&header, 8)? != method
            {
                return Err("Invalid local ZIP header");
            }
            let skip = short(&header, 26)? as u64 + short(&header, 28)? as u64;
            let offset = entry_offset
                .checked_add(30 + skip)
                .ok_or("Invalid data offset")?;
            if offset
                .checked_add(compressed as u64)
                .is_none_or(|v| v > self.central)
            {
                return Err("Member overlaps central directory");
            }
            if skip != 0 && compressed > 0 {
                self.input
                    .seek(SeekFrom::Start(offset))
                    .map_err(|_| "Invalid ZIP offset")?;
            }
            match method {
                0 => {
                    let mut raw = vec![0u8; compressed];
                    self.input
                        .read_exact(&mut raw)
                        .map_err(|_| "Truncated ZIP data")?;
                    raw
                }
                8 => inflate::member(&mut self.input, compressed, size)?,
                _ => unreachable!(),
            }
        };
        if self.scratch.capacity() > SCRATCH_RETAIN_LIMIT {
            self.scratch = Vec::new();
        }
        if decoded.len() != size {
            return Err("ZIP member length mismatch");
        }
        if inflate::crc32(&decoded) != entry_crc {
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
fn cp437(name: &[u8]) -> Result<String> {
    const HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■ ";
    static CHARS: std::sync::LazyLock<Vec<char>> =
        std::sync::LazyLock::new(|| HIGH.chars().collect());
    let chars = name.iter().map(|&b| {
        if b < 128 {
            b as char
        } else {
            CHARS[b as usize - 128]
        }
    });
    let mut text = String::new();
    text.try_reserve_exact(chars.clone().map(char::len_utf8).sum())
        .map_err(|_| MEMORY)?;
    text.extend(chars);
    Ok(text)
}

#[cfg(test)]
mod text_tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn entry_name_allocations_preserve_each_encoding() {
        assert_eq!(decode_name(b"plain.txt", false).unwrap(), "plain.txt");
        assert_eq!(decode_name(b"\x82\xb3\xff", false).unwrap(), "é│\u{a0}");
        assert_eq!(decode_name("枝/δ".as_bytes(), true).unwrap(), "枝/δ");
        let broken = b"\x80/x\xf0\x90";
        assert_eq!(
            decode_name(broken, true).unwrap(),
            String::from_utf8_lossy(broken)
        );
    }

    fn push_u16(out: &mut Vec<u8>, v: u16) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn push_u32(out: &mut Vec<u8>, v: u32) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn push_u64(out: &mut Vec<u8>, v: u64) {
        out.extend_from_slice(&v.to_le_bytes());
    }

    fn build_stored_zip(entries: &[(&str, &[u8], &[u8])], comment: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for &(name, data, file_comment) in entries {
            let off = out.len() as u32;
            let crc = inflate::crc32(data);
            let n = data.len() as u32;
            let name_b = name.as_bytes();
            push_u32(&mut out, 0x0403_4b50);
            for v in [20u16, 0x800, 0, 0, 0] {
                push_u16(&mut out, v);
            }
            for v in [crc, n, n] {
                push_u32(&mut out, v);
            }
            push_u16(&mut out, name_b.len() as u16);
            push_u16(&mut out, 0);
            out.extend_from_slice(name_b);
            out.extend_from_slice(data);

            push_u32(&mut cd, 0x0201_4b50);
            for v in [20u16, 20, 0x800, 0, 0, 0] {
                push_u16(&mut cd, v);
            }
            for v in [crc, n, n] {
                push_u32(&mut cd, v);
            }
            push_u16(&mut cd, name_b.len() as u16);
            push_u16(&mut cd, 0);
            push_u16(&mut cd, file_comment.len() as u16);
            push_u16(&mut cd, 0);
            push_u16(&mut cd, 0);
            push_u32(&mut cd, 0);
            push_u32(&mut cd, off);
            cd.extend_from_slice(name_b);
            cd.extend_from_slice(file_comment);
        }
        let cd_off = out.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&cd);
        push_u32(&mut out, 0x0605_4b50);
        for v in [0u16, 0, count, count] {
            push_u16(&mut out, v);
        }
        push_u32(&mut out, cd.len() as u32);
        push_u32(&mut out, cd_off);
        push_u16(&mut out, comment.len() as u16);
        out.extend_from_slice(comment);
        out
    }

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

    #[test]
    fn duplicate_names_resolve_to_first_entry_in_both_linear_and_indexed_modes() {
        // Linear mode (<= LINEAR_LOOKUP_LIMIT entries)
        let small = build_stored_zip(
            &[("dup.txt", b"first", b""), ("dup.txt", b"second", b"")],
            b"",
        );
        let mut arc = Archive::open(Cursor::new(&small)).unwrap();
        assert_eq!(arc.member("dup.txt").unwrap(), b"first");

        // Indexed mode (> LINEAR_LOOKUP_LIMIT entries)
        let mut items: Vec<(String, Vec<u8>)> = (0..40)
            .map(|i| (format!("file_{i:03}.txt"), format!("val_{i}").into_bytes()))
            .collect();
        items[5] = ("dup.txt".into(), b"first_indexed".to_vec());
        items[25] = ("dup.txt".into(), b"second_indexed".to_vec());
        let refs: Vec<(&str, &[u8], &[u8])> = items
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice(), b"".as_slice()))
            .collect();
        let big = build_stored_zip(&refs, b"");
        let mut arc = Archive::open(Cursor::new(&big)).unwrap();
        assert_eq!(arc.entries.len(), 40);
        assert!(arc.has("dup.txt"));
        assert!(!arc.has("missing.txt"));
        assert_eq!(arc.member("dup.txt").unwrap(), b"first_indexed");
        assert_eq!(arc.member("file_039.txt").unwrap(), b"val_39");
    }

    #[test]
    fn streaming_cd_handles_boundary_crossing_entries_and_file_comments() {
        // Exceed CD_STREAM_BUF (64 KiB) so records cross refill boundaries
        // with non-empty file comments that must be skipped accurately.
        let file_comment = vec![b'c'; 73];
        let items: Vec<(String, Vec<u8>)> = (0..1200)
            .map(|i| {
                (
                    format!("dir_{:02}/entry_{i:04}.txt", i % 17),
                    format!("body-{i}").into_bytes(),
                )
            })
            .collect();
        let refs: Vec<(&str, &[u8], &[u8])> = items
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice(), file_comment.as_slice()))
            .collect();
        let bytes = build_stored_zip(&refs, b"");
        let mut arc = Archive::open(Cursor::new(&bytes)).unwrap();
        assert_eq!(arc.entries.len(), 1200);
        assert_eq!(arc.member("dir_00/entry_0000.txt").unwrap(), b"body-0");
        assert_eq!(arc.member("dir_09/entry_1199.txt").unwrap(), b"body-1199");
        assert!(!arc.has("dir_00/entry_9999.txt"));
    }

    #[test]
    fn eocd_fallback_handles_long_comments_trailing_garbage_and_zip64_boundary() {
        // Comment > 4 KiB forces fallback from fast stack tail to 128 KiB tail.
        let long_comment = vec![b'z'; 5000];
        let bytes = build_stored_zip(&[("a.txt", b"ok", b"")], &long_comment);
        let mut arc = Archive::open(Cursor::new(&bytes)).unwrap();
        assert_eq!(arc.comment.len(), 5000);
        assert_eq!(arc.member("a.txt").unwrap(), b"ok");

        // Trailing bytes after EOCD also trigger fallback search.
        let mut with_tail = build_stored_zip(&[("a.txt", b"ok", b"")], b"short");
        with_tail.extend_from_slice(b"TRAILING_BYTES");
        let mut arc = Archive::open(Cursor::new(&with_tail)).unwrap();
        assert_eq!(arc.comment, "short");
        assert_eq!(arc.member("a.txt").unwrap(), b"ok");

        // ZIP64 locator positioned right at the 4 KiB boundary (end < 20 inside fast_buf).
        let payload = vec![b'x'; 8000];
        let mut base = build_stored_zip(&[("pad.bin", &payload, b"")], &vec![b'k'; 4070]);
        let eocd_pos = base.len() - 22 - 4070;
        let cd_size = word(&base, eocd_pos + 12).unwrap() as u64;
        let cd_off = word(&base, eocd_pos + 16).unwrap() as u64;
        let eocd = base.split_off(eocd_pos);
        let z64_off = base.len() as u64;
        // ZIP64 EOCD record (56 bytes)
        push_u32(&mut base, 0x0606_4b50);
        push_u64(&mut base, 44);
        push_u16(&mut base, 45);
        push_u16(&mut base, 45);
        push_u32(&mut base, 0);
        push_u32(&mut base, 0);
        push_u64(&mut base, 1);
        push_u64(&mut base, 1);
        push_u64(&mut base, cd_size);
        push_u64(&mut base, cd_off);
        // ZIP64 EOCD locator (20 bytes)
        push_u32(&mut base, 0x0706_4b50);
        push_u32(&mut base, 0);
        push_u64(&mut base, z64_off);
        push_u32(&mut base, 1);
        base.extend_from_slice(&eocd);
        let mut arc = Archive::open(Cursor::new(&base)).unwrap();
        assert_eq!(arc.entries.len(), 1);
        assert_eq!(arc.member("pad.bin").unwrap().len(), 8000);
    }

    #[test]
    fn rejects_inflated_count_truncated_cd_and_malformed_zip64() {
        // Declared count exceeds what can fit in CD size (must fail before allocation).
        let mut bogus_count = build_stored_zip(&[("a", b"1", b"")], b"");
        let eocd = bogus_count.len() - 22;
        bogus_count[eocd + 10..eocd + 12].copy_from_slice(&500u16.to_le_bytes());
        assert!(Archive::open(Cursor::new(&bogus_count)).is_err());

        // ZIP64 count > MAX_ENTRIES (200_000) rejected cleanly.
        let mut z64_huge = Vec::new();
        push_u32(&mut z64_huge, 0x0606_4b50);
        push_u64(&mut z64_huge, 44);
        push_u16(&mut z64_huge, 45);
        push_u16(&mut z64_huge, 45);
        push_u32(&mut z64_huge, 0);
        push_u32(&mut z64_huge, 0);
        push_u64(&mut z64_huge, MAX_ENTRIES + 1);
        push_u64(&mut z64_huge, MAX_ENTRIES + 1);
        push_u64(&mut z64_huge, 0);
        push_u64(&mut z64_huge, 0);
        push_u32(&mut z64_huge, 0x0706_4b50);
        push_u32(&mut z64_huge, 0);
        push_u64(&mut z64_huge, 0);
        push_u32(&mut z64_huge, 1);
        push_u32(&mut z64_huge, 0x0605_4b50);
        z64_huge.extend_from_slice(&[0u8; 18]);
        assert!(Archive::open(Cursor::new(&z64_huge)).is_err());

        // ZIP64 record size < 44 rejected.
        let mut z64_short = z64_huge.clone();
        z64_short[4..12].copy_from_slice(&20u64.to_le_bytes());
        z64_short[24..32].copy_from_slice(&0u64.to_le_bytes());
        z64_short[32..40].copy_from_slice(&0u64.to_le_bytes());
        assert!(Archive::open(Cursor::new(&z64_short)).is_err());

        // ZIP64 locator with multi-disk count (> 1) rejected.
        let mut z64_multidisk = z64_huge;
        z64_multidisk[24..32].copy_from_slice(&0u64.to_le_bytes());
        z64_multidisk[32..40].copy_from_slice(&0u64.to_le_bytes());
        z64_multidisk[56 + 16..56 + 20].copy_from_slice(&2u32.to_le_bytes());
        assert!(Archive::open(Cursor::new(&z64_multidisk)).is_err());
    }

    #[test]
    fn member_reads_deflated_with_large_extra_and_rejects_size_mismatches() {
        let plain = b"hello deflate world, hello deflate world, hello deflate world";
        let compressed = &[
            203, 72, 205, 201, 201, 87, 72, 73, 77, 203, 73, 44, 73, 85, 40, 207, 47, 202, 73, 209,
            81, 200, 32, 82, 16, 0,
        ];
        let crc = inflate::crc32(plain);
        let build_deflated = |compressed: &[u8], declared_size: u32, local_extra: &[u8]| {
            let mut out = Vec::new();
            let name = b"d.txt";
            push_u32(&mut out, 0x0403_4b50);
            for v in [20u16, 0x800, 8, 0, 0] {
                push_u16(&mut out, v);
            }
            for v in [crc, compressed.len() as u32, declared_size] {
                push_u32(&mut out, v);
            }
            push_u16(&mut out, name.len() as u16);
            push_u16(&mut out, local_extra.len() as u16);
            out.extend_from_slice(name);
            out.extend_from_slice(local_extra);
            out.extend_from_slice(compressed);
            let cd_off = out.len() as u32;
            let mut cd = Vec::new();
            push_u32(&mut cd, 0x0201_4b50);
            for v in [20u16, 20, 0x800, 8, 0, 0] {
                push_u16(&mut cd, v);
            }
            for v in [crc, compressed.len() as u32, declared_size] {
                push_u32(&mut cd, v);
            }
            push_u16(&mut cd, name.len() as u16);
            for v in [0u16, 0, 0, 0] {
                push_u16(&mut cd, v);
            }
            push_u32(&mut cd, 0);
            push_u32(&mut cd, 0);
            cd.extend_from_slice(name);
            out.extend_from_slice(&cd);
            push_u32(&mut out, 0x0605_4b50);
            for v in [0u16, 0, 1, 1] {
                push_u16(&mut out, v);
            }
            push_u32(&mut out, cd.len() as u32);
            push_u32(&mut out, cd_off);
            push_u16(&mut out, 0);
            out
        };

        // Large local extra (> 64 bytes) exercises fallback out of inline probe.
        let big_extra = vec![0xab; 256];
        let ok = build_deflated(compressed, plain.len() as u32, &big_extra);
        let mut arc = Archive::open(Cursor::new(&ok)).unwrap();
        assert_eq!(arc.member("d.txt").unwrap(), plain);

        // Declared size smaller than actual inflated length is rejected.
        let too_small = build_deflated(compressed, (plain.len() - 5) as u32, b"");
        let mut arc = Archive::open(Cursor::new(&too_small)).unwrap();
        assert!(arc.member("d.txt").is_err());

        // Declared size larger than actual inflated length is rejected.
        let too_large = build_deflated(compressed, (plain.len() + 5) as u32, b"");
        let mut arc = Archive::open(Cursor::new(&too_large)).unwrap();
        assert!(arc.member("d.txt").is_err());

        // A complete DEFLATE stream with padding beyond a refill still
        // needs a verified CRC and the whole declared compressed extent.
        let mut padded = compressed.to_vec();
        padded.resize(131073, 0);
        let large = build_deflated(&padded, plain.len() as u32, &big_extra);
        let mut arc = Archive::open(Cursor::new(large)).unwrap();
        assert_eq!(arc.member("d.txt").unwrap(), plain);
        assert!(arc.scratch.capacity() <= SCRATCH_RETAIN_LIMIT);
        arc.entries[0].crc ^= 1;
        assert_eq!(arc.member("d.txt"), Err("ZIP member checksum mismatch"));
        arc.entries[0].crc ^= 1;
        arc.input.get_mut().truncate(70_000);
        assert_eq!(arc.member("d.txt"), Err("Truncated ZIP data"));

        // Stored member with declared size != compressed size is rejected.
        let mut bad_stored = build_stored_zip(&[("s.txt", b"abcd", b"")], b"");
        let cd_pos = bad_stored
            .windows(4)
            .position(|w| w == b"PK\x01\x02")
            .unwrap();
        bad_stored[cd_pos + 24..cd_pos + 28].copy_from_slice(&10u32.to_le_bytes());
        let mut arc = Archive::open(Cursor::new(&bad_stored)).unwrap();
        assert!(arc.member("s.txt").is_err());
    }

    #[test]
    fn overlapping_members_still_hit_cumulative_expansion_limit() {
        // One 8 MiB stored member referenced by 20 distinct CD entries
        // (simulating an overlapping-member / quine zip bomb).
        let payload = vec![b'A'; 8 * 1024 * 1024];
        let crc = inflate::crc32(&payload);
        let n = payload.len() as u32;
        let mut out = Vec::new();
        let local_name = b"m00";
        push_u32(&mut out, 0x0403_4b50);
        for v in [20u16, 0x800, 0, 0, 0] {
            push_u16(&mut out, v);
        }
        for v in [crc, n, n] {
            push_u32(&mut out, v);
        }
        push_u16(&mut out, local_name.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(local_name);
        out.extend_from_slice(&payload);

        let cd_off = out.len() as u32;
        let mut cd = Vec::new();
        for i in 0..20 {
            let name = format!("m{i:02}");
            push_u32(&mut cd, 0x0201_4b50);
            for v in [20u16, 20, 0x800, 0, 0, 0] {
                push_u16(&mut cd, v);
            }
            for v in [crc, n, n] {
                push_u32(&mut cd, v);
            }
            push_u16(&mut cd, name.len() as u16);
            for v in [0u16, 0, 0, 0] {
                push_u16(&mut cd, v);
            }
            push_u32(&mut cd, 0);
            push_u32(&mut cd, 0); // all entries alias offset 0
            cd.extend_from_slice(name.as_bytes());
        }
        out.extend_from_slice(&cd);
        push_u32(&mut out, 0x0605_4b50);
        for v in [0u16, 0, 20, 20] {
            push_u16(&mut out, v);
        }
        push_u32(&mut out, cd.len() as u32);
        push_u32(&mut out, cd_off);
        push_u16(&mut out, 0);

        let mut arc = Archive::open(Cursor::new(&out)).unwrap();
        // TOTAL_LIMIT is 128 MiB -> 16 x 8 MiB succeed, 17th must fail.
        for i in 0..16 {
            assert_eq!(
                arc.member(&format!("m{i:02}")).unwrap().len(),
                payload.len()
            );
        }
        assert_eq!(arc.member("m16"), Err("Archive expansion limit exceeded"));
    }

    #[test]
    fn member_rejects_offset_past_central_directory() {
        let mut bytes = build_stored_zip(&[("a.txt", b"hello", b"")], b"");
        let cd_pos = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        bytes[cd_pos + 42..cd_pos + 46].copy_from_slice(&(cd_pos as u32).to_le_bytes());
        let mut arc = Archive::open(Cursor::new(&bytes)).unwrap();
        assert_eq!(
            arc.member("a.txt"),
            Err("Member overlaps central directory")
        );
    }
}

#[cfg(test)]
#[path = "../../tests/original/archive.rs"]
pub(crate) mod original_archive;
