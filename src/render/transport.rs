//! The driver supplies one optional local upload destination. Rendering
//! without it is deterministic and can always produce a complete frame.
use crate::{
    encoding::base64,
    formats::{deflate, image::Image},
};
use deflate::Packed;
use std::fmt::Write;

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
        let _ = write!(out, "\x1b_Ga=t,f=32,q=2,i={id},s={width},v={height},");
        self.begin(1, width, height);
        self.send(pixels, packed, false, out);
        self.record(out.len() - start);
    }

    pub fn enabled(&self) -> bool {
        self.local.is_some() || self.zlib
    }

    pub fn send(&mut self, pixels: &[u8], packed: &Packed, frame: bool, out: &mut String) {
        if let Some(local) = &mut self.local
            && let Some((kind, name)) = local.store(pixels)
        {
            self.mode = if kind == 's' {
                "kitty shm"
            } else {
                "kitty temp"
            };
            out.push_str("t=");
            out.push(kind);
            out.push(';');
            base64(name.as_bytes(), out);
            out.push_str("\x1b\\");
            return;
        }
        let fresh;
        let compressed = match packed {
            Packed::Zlib(bytes) if self.zlib => Some(bytes.as_ref()),
            Packed::Untried if self.zlib && pixels.len() >= 16384 => {
                fresh = deflate::graphics(pixels);
                fresh.as_deref()
            }
            _ => None,
        };
        if compressed.is_some() {
            self.mode = "kitty zlib";
            out.push_str("o=z,");
        }
        let data = compressed.unwrap_or(pixels);
        let mut blocks = data.chunks(3072).peekable();
        while let Some(block) = blocks.next() {
            chunk(out, block, blocks.peek().is_none(), frame);
        }
    }
}

pub(super) fn chunk(out: &mut String, data: &[u8], last: bool, frame: bool) {
    out.push_str(if last { "m=0;" } else { "m=1;" });
    base64(data, out);
    out.push_str("\x1b\\");
    if !last {
        out.push_str(if frame { "\x1b_Ga=f,q=2," } else { "\x1b_G" });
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
    fn failed_local_writes_use_only_negotiated_inline_paths() {
        let pixels = [36, 51, 80, 255].repeat(10000);
        let cached = Packed::prepare(&pixels, true);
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
