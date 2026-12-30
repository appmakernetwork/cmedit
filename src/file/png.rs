//! Feed a large PNG into the same decoder as in-memory images. Only the
//! current block, small metadata and the rolling decompression window need
//! to coexist with the raster. Validate every chunk, including the last one.
use crate::formats::{
    image::{
        Viewed,
        png::{self, Chunk},
    },
    inflate::{Segments, crc_update},
};
use std::io::{BufRead, BufReader, Read};

type Result<T> = std::result::Result<T, &'static str>;
const BLOCK: usize = 64 * 1024;

pub(super) fn streamable(signature: &[u8], size: u64) -> bool {
    // Once the file exceeds two input blocks, keep the compressed bytes
    // out of the document allocation even on ordinary photographs.
    signature.starts_with(png::MAGIC) && size >= 2 * BLOCK as u64
}
struct Input<'a, R> {
    file: BufReader<R>,
    stop: &'a (dyn Fn() -> bool + Sync),
    index: usize,
    left: usize,
    crc: u32,
    viewing: bool,
    missing_crcs: bool,
}
impl<R: Read> Input<'_, R> {
    fn get<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut data = [0; N];
        self.file
            .read_exact(&mut data)
            .map_err(|_| "Truncated PNG")?;
        Ok(data)
    }
    fn next(&mut self, started: bool) -> Result<Chunk> {
        if (self.stop)() {
            return Err("Image decoding cancelled");
        }
        self.left = u32::from_be_bytes(self.get()?) as usize;
        let kind = self.get::<4>()?;
        self.crc = crc_update(!0, &kind);
        let chunk = png::chunk(self.index, &kind, self.left, started)?;
        self.index += 1;
        Ok(chunk)
    }
    fn block(&mut self, bytes: &mut Vec<u8>) -> Result<()> {
        if (self.stop)() {
            return Err("Image decoding cancelled");
        }
        let n = self.left.min(BLOCK);
        bytes.reserve_exact(n.saturating_sub(bytes.len()));
        bytes.resize(n, 0);
        self.file
            .read_exact(bytes)
            .map_err(|_| "Truncated PNG chunk")?;
        self.left -= bytes.len();
        self.crc = crc_update(self.crc, bytes);
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        // Hash skipped metadata directly out of the reader. An ancillary
        // chunk between IDATs must not allocate a second input block.
        while self.left != 0 {
            if (self.stop)() {
                return Err("Image decoding cancelled");
            }
            let slice = self.file.fill_buf().map_err(|_| "Truncated PNG chunk")?;
            let n = self.left.min(slice.len());
            if n == 0 {
                return Err("Truncated PNG chunk");
            }
            self.crc = crc_update(self.crc, &slice[..n]);
            self.file.consume(n);
            self.left -= n;
        }
        let expected = u32::from_be_bytes(self.get()?);
        if self.index == 1 && self.viewing && expected == 0 {
            self.missing_crcs = true;
        }
        if expected != if self.missing_crcs { 0 } else { !self.crc } {
            return Err("Bad PNG checksum");
        }
        Ok(())
    }
    // Enter and leave with an open IDAT. On the final call the inflater
    // asks for one more segment to check for trailing compressed bytes.
    fn data(&mut self, bytes: &mut Vec<u8>) -> Result<bool> {
        loop {
            if self.left != 0 {
                self.block(bytes)?;
                return Ok(true);
            }
            self.finish()?;
            loop {
                match self.next(true)? {
                    Chunk::Data => break,
                    Chunk::Skip => self.finish()?,
                    Chunk::End => {
                        self.finish()?;
                        return Ok(false);
                    }
                    _ => return Err("Unexpected PNG chunk after image data"),
                }
            }
        }
    }
}
/// None asks the caller to rewind and try the bounded in-memory reader.
/// The streaming path cannot resolve out-of-order headers or palettes.
pub(super) fn try_stream<R: Read + Send>(
    source: R,
    stop: &(dyn Fn() -> bool + Sync),
) -> Option<Result<Viewed>> {
    match stream(source, stop, true) {
        Err("Missing PNG header" | "PNG palette image without PLTE") => None,
        result => Some(result),
    }
}
#[cfg(test)]
fn read<R: Read + Send>(
    source: R,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<crate::formats::image::Image> {
    stream(source, stop, false).map(|v| v.image)
}
fn stream<R: Read + Send>(
    source: R,
    stop: &(dyn Fn() -> bool + Sync),
    viewing: bool,
) -> Result<Viewed> {
    let mut stream = Input {
        file: BufReader::new(source),
        stop,
        index: 0,
        left: 0,
        crc: 0,
        viewing,
        missing_crcs: false,
    };
    if stream.get::<8>()? != png::MAGIC {
        return Err("Invalid PNG signature");
    }
    let (mut header, mut palette, mut alpha) = (vec![], vec![], vec![]);
    loop {
        match stream.next(false)? {
            Chunk::Header => stream.block(&mut header)?,
            Chunk::Palette => stream.block(&mut palette)?,
            Chunk::Alpha => stream.block(&mut alpha)?,
            Chunk::Data => break,
            Chunk::Skip => (),
            Chunk::End => return Err("Missing PNG image data"),
        }
        stream.finish()?;
    }
    let missing = stream.missing_crcs;
    png::decode(
        &header,
        &palette,
        &alpha,
        Segments::Stream(Box::new(move |buf| stream.data(buf))),
        stop,
        missing,
    )
    .map(|image| Viewed {
        image,
        warning: missing.then_some(png::UNVERIFIED),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::image;

    #[test]
    fn ordinary_photographs_use_a_single_reusable_input_block() {
        assert!(!streamable(png::MAGIC, 2 * BLOCK as u64 - 1));
        assert!(streamable(png::MAGIC, 2 * BLOCK as u64));
        assert!(!streamable(b"not a png", u64::MAX));
        let raw = vec![0x6d; 3 * BLOCK + 47];
        let mut input = Input {
            file: BufReader::new(&raw[..]),
            stop: &|| false,
            index: 1,
            left: raw.len(),
            crc: !0,
            viewing: false,
            missing_crcs: false,
        };
        let mut scratch = vec![0; BLOCK - 128];
        input.data(&mut scratch).unwrap();
        assert!(scratch.capacity() <= BLOCK);
        let address = scratch.as_ptr();
        for n in [BLOCK, BLOCK, 47] {
            input.data(&mut scratch).unwrap();
            assert_eq!(scratch.len(), n);
            assert_eq!(scratch.as_ptr(), address);
        }
        assert_eq!(input.crc, crc_update(!0, &raw));
    }

    #[test]
    fn streamed_ancillary_data_is_checked_even_when_it_spans_many_reads() {
        let start = include_bytes!("../../tests/fixtures/images/ct3-bd4-adam1.png");
        let end = start.len() - 12;
        let mut file = start[..end].to_vec();
        let n = 2 * BLOCK + 3;
        file.extend((n as u32).to_be_bytes());
        file.extend(b"tEXt");
        file.extend(std::iter::repeat_n(b'X', n));
        file.extend((!crc_update(!0, &file[end + 4..])).to_be_bytes());
        file.extend_from_slice(&start[end..]);
        assert_eq!(
            read(&file[..], &|| false).unwrap().pixels,
            image::read(start).unwrap().pixels
        );
        assert!(read(&file[..end + BLOCK], &|| false).is_err());
        file[end + BLOCK + 1] ^= 1;
        assert_eq!(read(&file[..], &|| false).unwrap_err(), "Bad PNG checksum");
    }

    #[test]
    fn streaming_validates_even_the_final_crc_and_end_marker() {
        let bytes = include_bytes!("../../tests/fixtures/images/ct6-bd16-adam1.png");
        let reference = image::read(bytes).unwrap();
        assert_eq!(
            read(&bytes[..], &|| false).unwrap().pixels,
            reference.pixels
        );
        for end in 0..bytes.len() {
            assert!(read(&bytes[..end], &|| false).is_err(), "length {end}");
        }
        for offset in [1, 13] {
            let mut broken = *bytes;
            broken[bytes.len() - offset] ^= 1;
            assert_eq!(
                read(&broken[..], &|| false).unwrap_err(),
                "Bad PNG checksum"
            );
        }
        assert!(read(&bytes[..], &|| true).is_err());
    }
    #[test]
    fn indexed_transparency_and_multiblock_decode_match_memory() {
        let bytes = include_bytes!("../../tests/fixtures/images/ct3-bd4-adam1.png");
        let mut source = image::read(bytes).unwrap();
        assert_eq!(read(&bytes[..], &|| false).unwrap().pixels, source.pixels);
        (source.width, source.height) = (1031, 512);
        let mut x = 109u32;
        source.pixels = (0..source.width * source.height)
            .map(|_| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                x.to_le_bytes()
            })
            .collect();
        let mut file = Vec::new();
        image::Encoding::Png
            .write(&source, &mut file, || false)
            .unwrap();
        assert!(file.len() > 1024 * 1024);
        assert_eq!(read(&file[..], &|| false).unwrap().pixels, source.pixels);
        assert_eq!(image::read(&file).unwrap().pixels, source.pixels);
        // Keep the zlib stream valid. The checksum worker must still
        // prevent a successful return, even if reconstruction finishes.
        let first_idat = file.windows(4).position(|tag| tag == b"IDAT").unwrap();
        let len = u32::from_be_bytes(file[first_idat - 4..first_idat].try_into().unwrap()) as usize;
        assert!(len >= 4096);
        let crc = first_idat + 4 + len;
        file[crc] ^= 1;
        assert_eq!(image::read(&file).unwrap_err(), "Bad PNG checksum");
        assert_eq!(read(&file[..], &|| false).unwrap_err(), "Bad PNG checksum");
        file[crc] ^= 1;
        let last = file.len() - 1;
        file[last] ^= 1;
        assert!(read(&file[..], &|| false).is_err());
    }
}
