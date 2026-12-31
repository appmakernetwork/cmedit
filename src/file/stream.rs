//! Bounded blocks feed the rope, with one queued read on large files.
//! Hold incomplete UTF-8 and a possible CRLF across short reads. The very
//! last logical line break belongs to Format, not the editable text.
use super::{BOM, MAX_OPEN};
use crate::{
    buffer::{Buffer, Builder, normalize},
    document::{Document, Eol, Format},
};
use std::io::{self, Read};

// Leave space for the carry and an allocation header in a 256 KiB block.
const CHUNK: usize = 256 * 1024 - 64;
// Large enough to share a valid block with the rope. Even if every
// byte needs a three-byte replacement, the result fits in 512 KiB.
const JOURNAL_CHUNK: usize = 160 * 1024 - 64;

// Let File fill the uninitialized spare capacity directly. A wrapper
// implementing only Read::read must first zero each block.
fn block(input: &mut impl Read, n: usize, prefix: &[u8]) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(n + 4)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    data.extend_from_slice(prefix);
    input.take(n as u64).read_to_end(&mut data)?;
    Ok(data)
}

pub(super) fn read(
    mut input: impl Read + Send,
    size: u64,
    stop: Option<&crate::jobs::Cancellation>,
) -> io::Result<Document> {
    let prefetched = if size >= 8 * 1024 * 1024
        && crate::platform::procstat::address_headroom().is_none()
        && std::thread::available_parallelism().is_ok_and(|n| n.get() > 1)
    {
        read_ahead(&mut input, size, stop)
    } else {
        None
    };
    let (builder, mut format) = match prefetched {
        Some(result) => result?,
        None => read_chunks(
            |n, prefix| block(&mut input, n, prefix),
            size,
            Content::File,
            stop,
        )?,
    };
    let (buffer, newline) = builder.finish();
    format.final_newline = newline;
    Ok(Document::new(buffer, format))
}

/// Overlap page faults with UTF-8 validation and indexing. A failed
/// spawn leaves the file untouched for the serial path. The main loader
/// owns all rope nodes, even when a read or cancellation fails partway.
fn read_ahead(
    input: &mut (impl Read + Send),
    size: u64,
    stop: Option<&crate::jobs::Cancellation>,
) -> Option<io::Result<(Builder, Format)>> {
    std::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let reader = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn_scoped(scope, move || {
                while !stop.is_some_and(crate::jobs::Cancellation::stopped) {
                    let part = block(input, CHUNK, &[]);
                    let full = part.as_ref().is_ok_and(|p| p.len() == CHUNK);
                    if send.send(part).is_err() || !full {
                        break;
                    }
                }
            })
            .ok()?;
        let result = read_chunks(
            |_, prefix| {
                let mut part = receive
                    .recv()
                    .map_err(|_| io::Error::other("Opening cancelled"))??;
                // A split scalar or CRLF fits the four spare bytes in block().
                if !prefix.is_empty() {
                    part.splice(..0, prefix.iter().copied());
                }
                Ok(part)
            },
            size,
            Content::File,
            stop,
        );
        // An early parser error may leave the reader waiting on a full queue.
        drop(receive);
        if reader.join().is_err() {
            return Some(Err(io::Error::other("Text reader stopped")));
        }
        Some(result)
    })
}

// A journal stores literal in-memory text. BOMs, CR and a final LF all
// belong to the body. Only recovery drafts allow damaged UTF-8.
enum Content {
    File,
    Journal { limit: u64, lossy: bool },
}

pub(crate) fn journal_body(
    mut input: impl Read,
    size: u64,
    limit: u64,
    lossy: bool,
) -> io::Result<Buffer> {
    let (builder, _) = read_chunks(
        |n, prefix| block(&mut input, n, prefix),
        size,
        Content::Journal { limit, lossy },
        None,
    )?;
    Ok(builder.into_buffer())
}

fn read_chunks(
    mut next: impl FnMut(usize, &[u8]) -> io::Result<Vec<u8>>,
    size: u64,
    content: Content,
    stop: Option<&crate::jobs::Cancellation>,
) -> io::Result<(Builder, Format)> {
    let file = matches!(content, Content::File);
    let mut output = 0u64;
    let mut tail = [0; 4];
    let mut carry = 0;
    let mut bytes = 0u64;
    let mut bom = false;
    let mut eol = Eol::Lf;
    let mut builder = Builder::default();
    let mut room = crate::platform::procstat::address_headroom();
    // Recovery runs before the first frame and can have several offers.
    let startup = if file { 0 } else { 3 * 1024 * 1024 };
    if room.is_some_and(|free| size > free.saturating_sub(startup) as u64) {
        return Err(io::ErrorKind::OutOfMemory.into());
    }
    loop {
        if stop.is_some_and(crate::jobs::Cancellation::stopped) {
            return Err(io::Error::other("Opening cancelled"));
        }
        if let Some(left) = room {
            // Leave space for the next read, CRLF normalization, and the
            // final balanced tree. At most one branch per 2 KiB leaf.
            let need = startup + CHUNK * 3 + bytes.max(output) as usize / 16;
            let free = if left >= need {
                left
            } else {
                crate::platform::procstat::address_headroom().unwrap_or(left)
            };
            if free < need {
                return Err(io::ErrorKind::OutOfMemory.into());
            }
            // Recheck only when the limit comes close.
            room = Some(free.saturating_sub(if file { 2 * CHUNK } else { 3 * CHUNK }));
        }
        // A damaged UTF-8 block can expand threefold. Keep it within
        // the size bound for shared rope chunks even in that case.
        let block = if file {
            CHUNK
        } else {
            JOURNAL_CHUNK.min((size - bytes) as usize + 1)
        };
        let mut data = next(block, &tail[..carry])?;
        let n = data.len() - carry;
        let last = n < block;
        if file && bytes == 0 {
            if data.iter().take(8192).any(|&b| b == 0) {
                return Err(io::Error::other("Binary file, unable to edit as text"));
            }
            bom = data.starts_with(BOM);
            if bom {
                data.drain(..BOM.len());
            }
        }
        bytes += n as u64;
        if file && bytes > MAX_OPEN {
            return Err(io::Error::other("File grew past editing limit"));
        }
        if !file && (bytes > size || (last && bytes != size) || data.contains(&0)) {
            return Err(io::Error::other("Changed or invalid journal body"));
        }
        carry = 0;
        // A complete UTF-8 chunk moves into the rope without copying.
        let mut text = match String::from_utf8(data) {
            Ok(s) => s,
            Err(err) if !last && err.utf8_error().error_len().is_none() => {
                let valid = err.utf8_error().valid_up_to();
                let mut data = err.into_bytes();
                carry = data.len() - valid;
                tail[..carry].copy_from_slice(&data[valid..]);
                data.truncate(valid);
                String::from_utf8(data).unwrap()
            }
            Err(err) if matches!(content, Content::Journal { lossy: true, .. }) => {
                let data = err.as_bytes();
                // A bad byte earlier in this block can hide a valid
                // multi-byte scalar split at the end of the same block.
                if !last && let Some(chunk) = data.utf8_chunks().last() {
                    let end = chunk.invalid();
                    if std::str::from_utf8(end).is_err_and(|e| e.error_len().is_none()) {
                        carry = end.len();
                        tail[..carry].copy_from_slice(end);
                    }
                }
                crate::encoding::try_lossy(&data[..data.len() - carry])
                    .map_err(|_| io::ErrorKind::OutOfMemory)?
            }
            Err(_) => return Err(io::Error::other("Invalid UTF-8, refusing a lossy edit")),
        };
        if let Content::Journal { limit, .. } = content {
            output += text.len() as u64;
            if output > limit {
                return Err(io::Error::other("Journal body too large"));
            }
        } else if !last && carry == 0 && text.ends_with('\r') {
            text.pop();
            tail[0] = b'\r';
            carry = 1;
        }
        if file && text.contains('\r') {
            if eol != Eol::CrLf {
                eol = Eol::detect(&text)
            }
            text = normalize(&text).into_owned();
        }
        builder.push_chunk(text);
        if last {
            break;
        }
    }
    Ok((
        builder,
        Format {
            eol,
            bom,
            ..Format::default()
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file;
    fn read(input: impl Read + Send, size: u64) -> io::Result<Document> {
        super::read(input, size, None)
    }
    struct Pieces<'a>(&'a [u8], usize);
    impl Read for Pieces<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.1.min(buf.len());
            self.0.read(&mut buf[..n])
        }
    }
    #[test]
    fn read_ahead_keeps_split_characters_and_stops_on_early_rejection() {
        for (lead, suffix) in [(1, "\r\n"), (2, "🌲"), (3, "🐚\n")] {
            let text = format!(
                "{}{}{}\r\n",
                "x".repeat(CHUNK - lead),
                suffix,
                "z".repeat(CHUNK)
            );
            let size = text.len() as u64;
            let (builder, mut format) = read_ahead(&mut Pieces(text.as_bytes(), 301), size, None)
                .unwrap()
                .unwrap();
            let (buffer, newline) = builder.finish();
            format.final_newline = newline;
            let expected = file::decode(text.as_bytes()).unwrap();
            assert_eq!(format, expected.format);
            assert!(buffer == expected.buffer);
        }
        // Enough input to fill the queue after the bad first block.
        let mut data = vec![b'a'; CHUNK * 5];
        data[0] = 0xff;
        assert!(
            read_ahead(&mut data.as_slice(), data.len() as u64, None)
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn literal_journal_blocks_preserve_separators_and_split_scalars() {
        for lead in [0, 1, 2, 3] {
            let mut bytes = b"\xef\xbb\xbf\r\n".to_vec();
            bytes.resize(JOURNAL_CHUNK - lead, b'x');
            bytes.extend_from_slice("🌲\r\nend\r\n".as_bytes());
            let len = bytes.len() as u64;
            for lossy in [false, true] {
                let b = journal_body(&bytes[..], len, len, lossy).unwrap();
                assert_eq!(b.text().as_bytes(), bytes);
            }
            bytes[10] = 255;
            bytes.push(0xc3);
            let len = bytes.len() as u64;
            assert!(journal_body(&bytes[..], len, len + 4, false).is_err());
            assert!(journal_body(&bytes[..], len, len + 3, true).is_err());
            let b = journal_body(&bytes[..], len, len + 4, true).unwrap();
            assert_eq!(b.text(), String::from_utf8_lossy(&bytes));
        }
        for (payload, size) in [(b"body".as_slice(), 3), (b"body", 5), (b"x\0", 2)] {
            assert!(journal_body(payload, size, 99, true).is_err());
        }
    }

    #[test]
    fn every_boundary_agrees_with_whole_file() {
        for s in [
            "",
            "\u{feff}",
            "\n",
            "\r",
            "\r\n",
            "\r\r\n",
            "\n\n\n",
            "\u{feff}雪🙂\r\nx\r\n",
            "\na\u{301}\r😄\rb\r\n",
        ] {
            let wanted = file::decode(s.as_bytes()).unwrap();
            for n in 1..=s.len() + 1 {
                let got = read(Pieces(s.as_bytes(), n), s.len() as u64).unwrap();
                assert_eq!(got.buffer, wanted.buffer, "{s:?}, split {n}");
                assert_eq!(got.format, wanted.format, "{s:?}, split {n}")
            }
        }
    }
    #[test]
    fn large_round_trips_and_broken_endings() {
        for n in [4095, 4096, 4097, 65532, 65533, 65534, 65535, 65536, 65537] {
            for sep in ["\n", "\r\n", "\r"] {
                let text = format!("{}🙂{sep}{}{sep}{sep}", "x".repeat(n), "雪".repeat(2000));
                let doc = read(text.as_bytes(), text.len() as u64).unwrap();
                let mut bytes = Vec::new();
                file::encode(&doc, &mut bytes).unwrap();
                assert_eq!(bytes, text.as_bytes());
            }
        }
        for s in [
            b"abc\xff".as_slice(),
            b"\xef\xbb",
            b"\r\xef",
            b"x\xf0\x80",
            b"\x00x",
        ] {
            assert!(read(Pieces(s, 1), s.len() as u64).is_err())
        }
    }

    #[test]
    fn full_reads_preserve_bom_utf8_newlines_and_edits_across_chunks() {
        for suffix in ["\r\n", "🙂\n", "雪\r", "\r🙂", "🦀\r\n\r\n"] {
            for split in 0..=suffix.len() {
                let mut text = format!(
                    "\u{feff}{}{}",
                    "a".repeat(CHUNK - BOM.len() - split),
                    suffix
                );
                text.push_str(&"x雪🙂".repeat(CHUNK / 4));
                let mut doc = read(Pieces(text.as_bytes(), 257), text.len() as u64).unwrap();
                let expected = file::decode(text.as_bytes()).unwrap();
                assert_eq!(doc.format, expected.format);
                assert!(doc.buffer == expected.buffer);
                let saved = doc.buffer.clone();
                let at = doc.buffer.byte_pos(CHUNK - 64);
                doc.buffer.replace(at, at, "β");
                assert!(saved == expected.buffer);
                assert_eq!(doc.buffer.bytes(), saved.bytes() + 2);
            }
        }
        let mut bytes = vec![b'a'; CHUNK - 1];
        bytes.extend_from_slice(b"\xf0\x9f\x92");
        assert!(read(bytes.as_slice(), bytes.len() as u64).is_err());
    }
}
