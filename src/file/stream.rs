//! One read buffer plus a partial rope leaf, irrespective of file size.
//! Hold incomplete UTF-8 and a possible CRLF across short reads. The very
//! last logical line break belongs to Format, not the editable text.
use super::{BOM, MAX_OPEN};
use crate::{
    buffer::{Builder, normalize},
    document::{Document, Eol, Format},
};
use std::io::{self, Read};

const CHUNK: usize = 64 * 1024;
pub(super) fn read(mut input: impl Read) -> io::Result<Document> {
    let mut scratch = vec![0u8; CHUNK + 4];
    let mut carry = 0;
    let mut bytes = 0u64;
    let mut first = true;
    let mut bom = false;
    let mut eol = Eol::Lf;
    let mut builder = Builder::default();
    loop {
        let n = match input.read(&mut scratch[carry..carry + CHUNK]) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            res => res?,
        };
        if bytes < 8192 && scratch[carry..carry + n.min(8192 - bytes as usize)].contains(&0) {
            return Err(io::Error::other("Binary file, unable to edit as text"));
        }
        bytes += n as u64;
        if bytes > MAX_OPEN {
            return Err(io::Error::other("File grew past editing limit"));
        }
        let end = carry + n;
        if first && end < BOM.len() && n != 0 {
            carry = end;
            continue;
        }
        if first {
            bom = scratch[..end].starts_with(BOM);
        }
        let start = if first && bom { BOM.len() } else { 0 };
        first = false;
        let data = &scratch[start..end];
        let mut text = match std::str::from_utf8(data) {
            Ok(s) => s,
            Err(err) if n != 0 && err.error_len().is_none() => {
                std::str::from_utf8(&data[..err.valid_up_to()]).unwrap()
            }
            Err(_) => return Err(io::Error::other("Invalid UTF-8, refusing a lossy edit")),
        };
        if n != 0 && text.ends_with('\r') {
            text = &text[..text.len() - 1]
        }
        if text.contains('\r') {
            if eol != Eol::CrLf {
                eol = Eol::detect(text)
            }
            builder.push(&normalize(text))
        } else {
            builder.push(text)
        }
        carry = data.len() - text.len();
        if n == 0 {
            break;
        }
        if carry > 0 {
            scratch.copy_within(end - carry..end, 0)
        }
    }
    let (buffer, final_newline) = builder.finish();
    Ok(Document::new(
        buffer,
        Format {
            eol,
            bom,
            final_newline,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file;
    struct Pieces<'a>(&'a [u8], usize);
    impl Read for Pieces<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.1.min(buf.len());
            self.0.read(&mut buf[..n])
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
                let got = read(Pieces(s.as_bytes(), n)).unwrap();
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
                let doc = read(text.as_bytes()).unwrap();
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
            assert!(read(Pieces(s, 1)).is_err())
        }
    }
}
