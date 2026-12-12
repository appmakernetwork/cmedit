//! Terminal lifetime and OS interaction. The driver owns the only instance.
#[cfg(unix)]
mod posix;
#[cfg(unix)]
use posix as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

use std::io::{self, Write};

pub enum Input {
    Eof,
    Timeout,
    Bytes(usize),
}

pub struct Terminal(os::Raw);

const ENTER:&[u8]=b"\x1b[?1049h\x1b[?7l\x1b[?25l\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[>1u\x1b]11;?\x1b\\\x1b[2J\x1b[H";
const LEAVE:&[u8]=b"\x1b[?2026l\x1b[<u\x1b[?2004l\x1b[?1004l\x1b[?1006l\x1b[?1002l\x1b[0m\x1b[0 q\x1b[?7h\x1b[?25h\x1b[?1049l";

impl Terminal {
    pub fn enter() -> io::Result<Self> {
        let term = Self(os::Raw::enter()?);
        let mut out = io::stdout().lock();
        out.write_all(ENTER)?;
        out.flush()?;
        Ok(term)
    }
    pub fn size(&self) -> (usize, usize) {
        let (rows, cols) = self.0.size().unwrap_or((24, 80));
        // Bound allocations even if the terminal reports absurd dimensions.
        if rows == 0 || cols == 0 {
            (24, 80)
        } else {
            (rows.min(1024), cols.min(4096))
        }
    }
    pub fn read(&mut self, data: &mut [u8], timeout_ms: i32) -> io::Result<Input> {
        self.0.read(data, timeout_ms)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let mut out = io::stdout().lock();
        let _ = out.write_all(LEAVE);
        let _ = out.flush();
    }
}
