//! The driver supplies one optional local upload destination. Rendering
//! without it is deterministic and can always produce a complete frame.
use crate::{
    encoding::base64,
    formats::{deflate, image::Image},
};
use deflate::Packed;
use std::{borrow::Cow, fmt::Write, io};

pub(crate) trait Local {
    fn prepare(&mut self, frames: usize, bytes: usize) -> bool;
    fn store(&mut self, rgba: &[u8]) -> Option<(char, &str)>;
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Stats {
    pub placements: u64,
    pub wire: u64,
    pub mode: &'static str,
}

pub(super) struct Transport<'a> {
    pub local: Option<&'a mut dyn Local>,
    pub zlib: bool,
    pub stats: Stats,
    pub mode: &'static str,
}

/// Select local versus inline transfer before writing the APC. The same
/// geometry is used if the local backing store runs out mid-animation.
#[derive(Copy, Clone)]
pub(super) enum Command {
    Display(usize, usize),
    Upload(u32),
    Frame(u32),
}
impl Command {
    pub fn frame(self) -> bool {
        matches!(self, Self::Frame(_))
    }
    pub fn write(
        self,
        out: &mut String,
        (w, h): (usize, usize),
        local: Option<char>,
        compressed: bool,
    ) {
        out.push_str(match self {
            Self::Display(..) => "\x1b_Ga=T,f=32,",
            Self::Upload(_) => "\x1b_Ga=t,f=32,",
            Self::Frame(_) => "\x1b_Ga=f,i=1,f=32,",
        });
        if let Some(kind) = local {
            let _ = write!(out, "t={kind},");
        }
        if matches!(self, Self::Display(..)) {
            out.push_str("i=1,");
        }
        out.push_str("q=2,");
        if compressed {
            out.push_str("o=z,");
        }
        if let Self::Upload(id) = self {
            let _ = write!(out, "i={id},");
        }
        let _ = write!(out, "s={w},v={h}");
        match self {
            Self::Display(c, r) => {
                let _ = write!(out, ",c={c},r={r}");
            }
            Self::Frame(ms) => {
                let _ = write!(out, ",z={ms}");
            }
            Self::Upload(_) => {}
        }
        out.push(if local.is_some() { ';' } else { ',' });
    }
}
// The surrounding frame is small even for a large picture. Insert
// the encoded body at this offset in the final write, keeping the
// immutable image alive by borrowing it only until the write returns.
pub(super) struct Inline<'a> {
    pub offset: usize,
    pub source: Source<'a>,
}
pub(super) enum Source<'a> {
    Ready(Packet<'a>),
    Sixel(super::graphics::Samples<'a>),
    Frame(super::graphics::Deferred<'a>),
}
pub(super) struct Packet<'a> {
    pub frame: bool,
    pub data: Body<'a>,
}
pub(super) enum Body<'a> {
    Bytes(Cow<'a, [u8]>),
    Samples(super::graphics::Samples<'a>),
    Banded(super::graphics::Samples<'a>, deflate::Bands),
}
impl Packet<'_> {
    fn send(self, buffer: &mut String, out: &mut impl io::Write) -> io::Result<usize> {
        let mut sent = 0;
        let capacity = match &self.data {
            Body::Bytes(bytes) => {
                BATCH.min(4 * bytes.len().div_ceil(3) + 17 * bytes.len().div_ceil(3072))
            }
            _ => BATCH,
        };
        // Batching saves writes on an ordinary connection. One complete
        // packet is enough when the process is close to its address cap.
        let packet_bytes = 4096 + 6 + continuation(self.frame).len();
        let batch = if buffer.try_reserve_exact(capacity).is_ok() {
            BATCH
        } else {
            buffer
                .try_reserve_exact(packet_bytes)
                .map_err(io::Error::other)?;
            packet_bytes
        };
        // A short write must not require resampling a row or retaining
        // a base64 copy of the entire picture.
        let mut send = |part: &[u8], last| -> io::Result<()> {
            chunk(buffer, part, last, self.frame);
            if buffer.len() + packet_bytes > batch || last {
                out.write_all(buffer.as_bytes())?;
                sent += buffer.len();
                buffer.clear();
            }
            Ok(())
        };
        match self.data {
            Body::Bytes(bytes) => {
                let mut parts = bytes.chunks(3072).peekable();
                while let Some(part) = parts.next() {
                    send(part, parts.peek().is_none())?;
                }
            }
            Body::Banded(samples, scratch) => {
                // Every non-final Kitty chunk must contain a multiple of
                // three bytes. Carry the tail of a compressed band into
                // the first packet of its successor.
                let mut pending = [0; 3072];
                let mut used = 0;
                scratch.encode(samples.pixels(), |mut bytes| {
                    while !bytes.is_empty() {
                        if used == pending.len() {
                            send(&pending, false)?;
                            used = 0;
                        }
                        let n = bytes.len().min(pending.len() - used);
                        pending[used..used + n].copy_from_slice(&bytes[..n]);
                        used += n;
                        bytes = &bytes[n..];
                    }
                    Ok(())
                })?;
                send(&pending[..used], true)?;
            }
            Body::Samples(samples) => {
                let mut block = [[0; 4]; 3072 / 4];
                let mut pixels = samples.pixels();
                let mut left = samples.len();
                while left > 0 {
                    let n = left.min(block.len());
                    for (dst, src) in block[..n].iter_mut().zip(&mut pixels) {
                        *dst = src;
                    }
                    left -= n;
                    send(block[..n].as_flattened(), left == 0)?;
                }
            }
        }
        Ok(sent)
    }
}

const BATCH: usize = 16 * (4096 + 9);

/// Interleave terminal commands with their pixel bodies in wire order.
/// The same bounded encoding buffer serves every frame of an animation.
pub(super) fn write_frame(
    commands: &[u8],
    bodies: Vec<Inline<'_>>,
    stats: &mut Stats,
    out: &mut impl io::Write,
) -> io::Result<usize> {
    let mut start = 0;
    let mut bytes = commands.len();
    let mut buffer = String::new();
    for body in bodies {
        out.write_all(&commands[start..body.offset])?;
        start = body.offset;
        let packet = match body.source {
            Source::Ready(packet) => packet,
            Source::Frame(frame) => frame.prepare(&mut buffer, stats),
            Source::Sixel(samples) => {
                bytes += super::graphics::stream_sixel(samples, &mut buffer, out)?;
                continue;
            }
        };
        bytes += packet.send(&mut buffer, out)?;
    }
    out.write_all(&commands[start..])?;
    Ok(bytes)
}
impl Transport<'_> {
    // Reserve an entire animation at once. An over-budget animation must
    // never unlink one of its own earlier frames while still uploading.
    pub fn begin(&mut self, count: usize, width: usize, height: usize) {
        if let Some(local) = &mut self.local
            && !local.prepare(count, count * width * height * 4)
        {
            self.local = None;
        }
        self.mode = "kitty direct";
    }

    pub fn record(&mut self, bytes: usize) {
        self.stats.placements += 1;
        self.stats.wire += bytes as u64;
        self.stats.mode = self.mode;
    }

    pub fn upload(&mut self, out: &mut String, id: u32, img: &Image) {
        self.upload_rgba(
            out,
            id,
            img.width,
            img.height,
            img.pixels.as_flattened(),
            &Packed::Untried,
        );
    }

    pub fn upload_rgba(
        &mut self,
        out: &mut String,
        id: u32,
        width: usize,
        height: usize,
        pixels: &[u8],
        packed: &Packed,
    ) {
        let start = out.len();
        self.begin(1, width, height);
        self.send(pixels, packed, (width, height), Command::Upload(id), out);
        self.record(out.len() - start);
    }

    pub fn enabled(&self) -> bool {
        self.local.is_some() || self.zlib
    }

    pub fn send(
        &mut self,
        pixels: &[u8],
        packed: &Packed,
        size: (usize, usize),
        command: Command,
        out: &mut String,
    ) {
        let data = self
            .begin_packet(Cow::Borrowed(pixels), packed, size, command, out)
            .unwrap_or_else(|_| {
                command.write(out, size, None, false);
                Some(Cow::Borrowed(pixels))
            });
        if let Some(data) = data {
            chunks(out, &data, command.frame());
        }
    }

    // Local transports write the short object name immediately. Inline
    // transfers can borrow an existing raster or take ownership of a
    // resampled one. Drop the latter here if compression succeeded.
    pub fn begin_packet<'a>(
        &mut self,
        pixels: Cow<'a, [u8]>,
        packed: &'a Packed,
        size: (usize, usize),
        command: Command,
        out: &mut String,
    ) -> Result<Option<Cow<'a, [u8]>>, std::collections::TryReserveError> {
        if let Some(local) = &mut self.local
            && let Some((kind, name)) = local.store(&pixels)
        {
            self.mode = if kind == 's' {
                "kitty shm"
            } else {
                "kitty temp"
            };
            command.write(out, size, Some(kind), false);
            base64(name.as_bytes(), out);
            out.push_str("\x1b\\");
            return Ok(None);
        }
        let compressed = match packed {
            Packed::Zlib(bytes) if self.zlib => Some(Cow::Borrowed(&bytes[..])),
            Packed::Untried if self.zlib && pixels.len() >= 16384 => {
                deflate::try_graphics(&pixels, &|| false)?.map(Cow::Owned)
            }
            _ => None,
        };
        if compressed.is_some() {
            self.mode = "kitty zlib";
        }
        command.write(out, size, None, compressed.is_some());
        Ok(Some(compressed.unwrap_or(pixels)))
    }
}
pub(super) fn chunks(out: &mut String, data: &[u8], frame: bool) {
    let mut blocks = data.chunks(3072).peekable();
    while let Some(block) = blocks.next() {
        chunk(out, block, blocks.peek().is_none(), frame);
    }
}

fn continuation(frame: bool) -> &'static str {
    if frame { "\x1b_Ga=f,q=2," } else { "\x1b_G" }
}

pub(super) fn chunk(out: &mut String, data: &[u8], last: bool, frame: bool) {
    out.push_str(if last { "m=0;" } else { "m=1;" });
    base64(data, out);
    out.push_str("\x1b\\");
    if !last {
        out.push_str(continuation(frame));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::inflate::zlib;

    struct Full;
    impl Local for Full {
        fn prepare(&mut self, _: usize, _: usize) -> bool {
            true
        }
        fn store(&mut self, _: &[u8]) -> Option<(char, &str)> {
            None
        }
    }

    #[test]
    fn streamed_data_preserves_packet_boundaries_even_with_short_writes() {
        #[derive(Default)]
        struct Short {
            output: Vec<u8>,
            largest: usize,
        }
        impl io::Write for Short {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.largest = self.largest.max(data.len());
                let n = data.len().min(113);
                self.output.extend_from_slice(&data[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let raw: Vec<_> = (0..500_000).map(|i| (i * 17 + 93) as u8).collect();
        for len in [1, 2, 2999, 3071, 3072, 3073, 49151, 49152, 49153, 500_000] {
            let data = &raw[..len];
            let mut expected = "head".to_string();
            chunks(&mut expected, data, false);
            expected.push_str("tail");
            let inline = Inline {
                offset: 4,
                source: Source::Ready(Packet {
                    frame: false,
                    data: Body::Bytes(Cow::Borrowed(data)),
                }),
            };
            let mut dest = Short::default();
            let count =
                write_frame(b"headtail", vec![inline], &mut Stats::default(), &mut dest).unwrap();
            assert_eq!(count, expected.len());
            assert!(dest.output == expected.as_bytes());
            assert!(dest.largest <= 16 * (4096 + 9));
        }
    }

    #[test]
    fn failed_local_writes_use_only_negotiated_inline_paths() {
        let pixels = [36, 51, 80, 255].repeat(10000);
        let cached = Packed::prepare(&pixels, true, &|| false);
        for (advertised, prepared, compressed) in [
            (false, &cached, false),
            (true, &cached, true),
            (true, &Packed::Untried, true),
            (true, &Packed::Raw, false),
        ] {
            let mut tx = Transport {
                local: Some(&mut Full),
                zlib: advertised,
                stats: Stats::default(),
                mode: "",
            };
            let mut out = String::new();
            tx.upload_rgba(&mut out, 101, 100, 100, &pixels, prepared);
            assert_eq!(tx.stats.placements, 1);
            assert_eq!(tx.stats.wire, out.len() as u64);
            assert!(!out.contains("t=s") && !out.contains("t=t"));
            assert_eq!(out.contains("o=z"), compressed);
            let mut raw = vec![];
            for packet in out.split_terminator("\x1b\\") {
                let (_, data) = packet.split_once(';').unwrap();
                assert!(data.len() <= 4096);
                crate::encoding::append64(data, &mut raw).unwrap();
            }
            if compressed {
                raw = zlib(&raw, pixels.len()).unwrap();
            }
            assert_eq!(raw, pixels);
        }
    }
}
