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

#[cfg(unix)]
mod clipboard;
#[cfg(windows)]
#[path = "clipboard_windows.rs"]
mod clipboard;

pub fn paste() -> Option<String> {
    clipboard::run(None)
}

pub fn copy(text: &str) {
    if clipboard::run(Some(text)).is_none() && text.len() <= 64 * 1024 {
        let mut out = io::stdout().lock();
        let _ = out
            .write_all(osc52(text).as_bytes())
            .and_then(|()| out.flush());
    }
}

fn osc52(text: &str) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(8 + text.len().div_ceil(3) * 4);
    s.push_str("\x1b]52;c;");
    for part in text.as_bytes().chunks(3) {
        let mut n = 0u32;
        for i in 0..3 {
            n = (n << 8) | part.get(i).copied().unwrap_or(0) as u32;
        }
        for i in 0..4 {
            s.push(if i > part.len() {
                '='
            } else {
                CHARS[((n >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    s.push('\x07');
    s
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_escape_is_bounded_to_base64() {
        for (text, encoded) in [
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("\x1b\x07", "Gwc="),
            ("界", "55WM"),
        ] {
            assert_eq!(osc52(text), format!("\x1b]52;c;{encoded}\x07"))
        }
    }
}

pub(crate) use os::rename_new;

#[cfg(test)]
mod rename_tests {
    use super::*;
    #[test]
    fn no_replace_even_for_files_and_directories() {
        let dir =
            std::env::temp_dir().join(format!("cmedit-rs-test-rename-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let a = dir.join("one");
        let b = dir.join("two");
        std::fs::write(&a, "from").unwrap();
        std::fs::write(&b, "to").unwrap();
        assert!(rename_new(&a, &b).is_err());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "to");
        std::fs::remove_file(&b).unwrap();
        rename_new(&a, &b).unwrap();
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "from");
        std::fs::remove_file(&b).unwrap();
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        assert!(rename_new(&a, &b).is_err());
        assert!(a.is_dir() && b.is_dir());
        std::fs::remove_dir(&b).unwrap();
        rename_new(&a, &b).unwrap();
        std::fs::remove_dir(&b).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
