//! Terminal lifetime and OS interaction. The driver owns the only instance.
#[cfg(unix)]
pub mod control;
#[cfg(windows)]
#[path = "control_windows.rs"]
pub mod control;
pub mod fonts;
pub mod gui;
pub(crate) mod local_pixels;
#[cfg(unix)]
mod posix;
#[cfg(unix)]
pub mod process;
#[cfg(windows)]
#[path = "process_windows.rs"]
pub mod process;
pub(crate) mod procstat;
#[cfg(unix)]
pub mod pty;
#[cfg(windows)]
#[path = "pty_windows.rs"]
pub mod pty;
#[cfg(unix)]
use posix as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

use std::io::{self, Write};

/// Reject links, directories and special files before a preview or copy,
/// then verify the acquired handle. A swapped FIFO must not block a job.
pub(crate) fn open_regular(path: &std::path::Path) -> io::Result<std::fs::File> {
    let err = || io::Error::new(io::ErrorKind::InvalidInput, "Not a regular file");
    if !path.symlink_metadata()?.is_file() {
        return Err(err());
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        unsafe extern "C" {
            fn cm_preview_flags() -> std::os::raw::c_int;
        }
        // SAFETY: reads compile-time flag constants, with no side effects.
        opts.custom_flags(unsafe { cm_preview_flags() });
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = opts.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(err());
    }
    Ok(file)
}

pub enum Input {
    Child,
    Eof,
    Timeout,
    Bytes(usize),
}

pub struct Terminal {
    raw: os::Raw,
}

const ENTER:&[u8]=b"\x1b[22;0t\x1b[?1049h\x1b[?7l\x1b[?25l\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[>1u\x1b[?u\x1b_Gi=31,a=q,t=d,f=24,s=1,v=1;AAAA\x1b\\";
const MEASURE: &[u8] =
    b"\x1b[16t\x1b[14t\x1b[?1016$p\x1b[>0q\x1b[H  \x1b[2b\x1b[?6n\x1b[c\x1b[2J\x1b[H";
const LEAVE:&[u8]=b"\x1b[?2026l\x1b[<u\x1b[?2004l\x1b[?1004l\x1b[?1016l\x1b]22;default\x07\x1b]112\x07\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[0m\x1b[0 q\x1b[?7h\x1b[?25h\x1b[?1049l\x1b[23;0t";

/// Text for an OSC string. A control character could end it early.
fn osc_text(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(240)
        .collect()
}

impl Terminal {
    /// Enter saved the shell's title and drop restores it.
    pub(crate) fn title(out: &mut impl Write, s: &str) -> io::Result<()> {
        write!(out, "\x1b]0;{}\x07", osc_text(s))
    }
    /// OSC 9 posts a desktop notification where the terminal supports it.
    pub(crate) fn notify(out: &mut impl Write, s: &str) -> io::Result<()> {
        write!(out, "\x1b]9;{}\x07", osc_text(s))
    }
    pub(crate) fn query_colors(out: &mut impl Write) -> io::Result<()> {
        out.write_all(b"\x1b]11;?\x1b\\")?;
        for index in 0..16 {
            write!(out, "\x1b]4;{index};?\x07")?;
        }
        Ok(())
    }
    pub(crate) fn query_compression(out: &mut impl Write) -> io::Result<()> {
        // A terminal ignoring o=z should reject this short 8x8 RGB image.
        let zlib = crate::formats::deflate::graphics_stream(&[0; 192]);
        let mut query = String::from("\x1b_Gi=33,s=8,v=8,a=q,t=d,f=24,o=z;");
        crate::encoding::base64(&zlib, &mut query);
        query.push_str("\x1b\\");
        out.write_all(query.as_bytes())
    }
    pub fn enter() -> io::Result<Self> {
        let term = Self {
            raw: os::Raw::enter()?,
        };
        let mut out = io::stdout().lock();
        out.write_all(ENTER)?;
        Self::query_colors(&mut out)?;
        Self::query_compression(&mut out)?;
        out.write_all(MEASURE)?;
        out.flush()?;
        Ok(term)
    }
    /// Share the resize wakeup with workers. Systems without a pollable
    /// terminal continue to use the timed fallback.
    pub(crate) fn notifier(&self) -> Option<crate::jobs::Notify> {
        #[cfg(unix)]
        {
            self.raw.notifier()
        }
        #[cfg(windows)]
        {
            None
        }
    }
    pub fn size(&self) -> (usize, usize) {
        self.geometry().0
    }
    pub(crate) fn geometry(&self) -> ((usize, usize), (usize, usize)) {
        let (rows, cols, width, height) = self.raw.size().unwrap_or((24, 80, 0, 0));
        // Bound allocations even if the terminal reports absurd dimensions.
        if rows == 0 || cols == 0 {
            ((24, 80), (0, 0))
        } else {
            (
                (rows.min(1024), cols.min(4096)),
                (width / cols, height / rows),
            )
        }
    }
    pub fn read(&mut self, data: &mut [u8], timeout_ms: i32) -> io::Result<Input> {
        self.raw.read(data, timeout_ms)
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

pub fn copy_png(bytes: &[u8]) -> bool {
    clipboard::copy_png(bytes)
}
pub fn paste() -> Option<String> {
    clipboard::run(None)
}

pub fn copy(text: &str, terminal: bool) {
    if clipboard::run(Some(text)).is_none() && terminal && text.len() <= 64 * 1024 {
        let mut out = io::stdout().lock();
        let _ = out
            .write_all(osc52(text).as_bytes())
            .and_then(|()| out.flush());
    }
}

fn osc52(text: &str) -> String {
    let mut s = String::with_capacity(8 + text.len().div_ceil(3) * 4);
    s.push_str("\x1b]52;c;");
    crate::encoding::base64(text.as_bytes(), &mut s);
    s.push('\x07');
    s
}
/// Only an explicitly supplied inherited FIFO can be a one-shot document.
/// Ordinary file selection and speculative previews keep rejecting devices.
pub(crate) fn inherited_pipe(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        matches!(
            path.parent().and_then(|p| p.to_str()),
            Some("/dev/fd" | "/proc/self/fd")
        ) && path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|s| s.parse::<u32>().ok())
            .is_some_and(|fd| fd > 2)
            && path.metadata().is_ok_and(|m| m.file_type().is_fifo())
    }
    #[cfg(windows)]
    {
        let _ = path;
        false
    }
}
pub(crate) fn open_inherited_pipe(path: &std::path::Path) -> io::Result<std::fs::File> {
    #[cfg(unix)]
    if inherited_pipe(path) {
        use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
        unsafe extern "C" {
            fn cm_pipe_flags() -> std::os::raw::c_int;
        }
        // SAFETY: this is a platform constant. Open a new handle to keep
        // cancellation responsive without changing flags on the caller's fd.
        let flags = unsafe { cm_pipe_flags() };
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(path)?;
        if file.metadata()?.file_type().is_fifo() {
            return Ok(file);
        }
    }
    #[cfg(windows)]
    let _ = path;
    Err(io::Error::other("Expected an inherited pipe"))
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

pub(crate) use os::{local_parts, rename_new};

#[cfg(unix)]
pub(crate) fn file_identity(meta: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(test)]
mod rename_tests {
    use super::*;
    #[test]
    fn no_replace_even_for_files_and_directories() {
        let dir = std::env::temp_dir().join(format!("cmedit-test-rename-{}", std::process::id()));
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

#[cfg(unix)]
pub(crate) fn copy_link(source: &std::path::Path, target: &std::path::Path) -> io::Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(source)?, target)
}
#[cfg(windows)]
pub(crate) fn copy_link(_: &std::path::Path, _: &std::path::Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(crate) fn transfer_mode(meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        u64::from(meta.permissions().mode() & 0o777)
    }
    #[cfg(windows)]
    {
        if meta.is_dir() { 0o755 } else { 0o644 }
    }
}
pub(crate) fn upload_mode(file: &std::fs::File, mode: Option<u64>) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if mode.is_some_and(|m| m & 0o100 != 0) {
            file.set_permissions(std::fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(windows)]
    let _ = (file, mode);
    Ok(())
}

pub(crate) fn hostname() -> &'static str {
    static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn gethostname(name: *mut std::ffi::c_char, len: usize) -> std::ffi::c_int;
            }
            let mut buf = [0u8; 256];
            // SAFETY: gethostname writes at most the length supplied.
            if unsafe { gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0
                && let Ok(host) = std::ffi::CStr::from_bytes_until_nul(&buf)
                && let Ok(host) = host.to_str()
            {
                return host.to_owned();
            }
        }
        std::env::var("COMPUTERNAME").unwrap_or_default()
    })
}
