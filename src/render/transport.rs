//! The driver supplies one optional local upload destination. Rendering
//! without it is deterministic and can always produce a complete frame.
use crate::{encoding::base64, formats::deflate};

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

    pub fn enabled(&self) -> bool {
        self.local.is_some() || self.zlib
    }

    pub fn send(&mut self, pixels: &[u8], frame: bool, out: &mut String) {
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
        let compressed = self.zlib.then(|| deflate::graphics(pixels)).flatten();
        if compressed.is_some() {
            self.mode = "kitty zlib";
            out.push_str("o=z,");
        }
        let data = compressed.as_deref().unwrap_or(pixels);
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
