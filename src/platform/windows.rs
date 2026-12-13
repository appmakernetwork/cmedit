//! Windows 10+ console in virtual terminal mode.
use super::Input;
use std::{ffi::c_void, io, ptr};

type Handle = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Coord {
    x: i16,
    y: i16,
}
#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i16,
    top: i16,
    right: i16,
    bottom: i16,
}
#[repr(C)]
#[derive(Default)]
struct Info {
    size: Coord,
    cursor: Coord,
    attributes: u16,
    window: Rect,
    maximum: Coord,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetStdHandle(n: u32) -> Handle;
    fn GetConsoleMode(h: Handle, m: *mut u32) -> i32;
    fn SetConsoleMode(h: Handle, m: u32) -> i32;
    fn GetConsoleCP() -> u32;
    fn GetConsoleOutputCP() -> u32;
    fn SetConsoleCP(cp: u32) -> i32;
    fn SetConsoleOutputCP(cp: u32) -> i32;
    fn GetConsoleScreenBufferInfo(h: Handle, info: *mut Info) -> i32;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn ReadFile(h: Handle, data: *mut u8, n: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
}

pub struct Raw {
    input: Handle,
    output: Handle,
    in_mode: u32,
    out_mode: u32,
    in_cp: u32,
    out_cp: u32,
}
impl Raw {
    pub fn enter() -> io::Result<Self> {
        // SAFETY: standard handles are process-owned. Out parameters are local.
        unsafe {
            let input = GetStdHandle(-10i32 as u32);
            let output = GetStdHandle(-11i32 as u32);
            let (mut in_mode, mut out_mode) = (0, 0);
            if GetConsoleMode(input, &mut in_mode) == 0
                || GetConsoleMode(output, &mut out_mode) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let raw = Self {
                input,
                output,
                in_mode,
                out_mode,
                in_cp: GetConsoleCP(),
                out_cp: GetConsoleOutputCP(),
            };
            if SetConsoleMode(output, out_mode | 5) == 0
                || SetConsoleMode(input, 0x0200 | 0x0080) == 0
                || SetConsoleCP(65001) == 0
                || SetConsoleOutputCP(65001) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(raw)
        }
    }
    pub fn size(&self) -> io::Result<(usize, usize, usize, usize)> {
        let mut info = Info::default();
        // SAFETY: layout is CONSOLE_SCREEN_BUFFER_INFO.
        if unsafe { GetConsoleScreenBufferInfo(self.output, &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let w = info.window;
        Ok((
            (w.bottom - w.top + 1) as usize,
            (w.right - w.left + 1) as usize,
            0,
            0,
        ))
    }
    pub fn read(&self, data: &mut [u8], timeout_ms: i32) -> io::Result<Input> {
        let mut n = 0;
        // SAFETY: synchronous read, with a buffer of at least the stated size.
        unsafe {
            match WaitForSingleObject(self.input, timeout_ms as u32) {
                258 => return Ok(Input::Timeout),
                0 => {}
                _ => return Err(io::Error::last_os_error()),
            }
            if ReadFile(
                self.input,
                data.as_mut_ptr(),
                data.len().min(u32::MAX as usize) as u32,
                &mut n,
                ptr::null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(if n == 0 {
            Input::Eof
        } else {
            Input::Bytes(n as usize)
        })
    }
}
impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: restore the same console handles and code pages captured at entry.
        unsafe {
            SetConsoleMode(self.input, self.in_mode);
            SetConsoleMode(self.output, self.out_mode);
            SetConsoleCP(self.in_cp);
            SetConsoleOutputCP(self.out_cp);
        }
    }
}

pub(crate) fn rename_new(from: &std::path::Path, to: &std::path::Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileW(from: *const u16, to: *const u16) -> i32;
    }
    let path = |p: &std::path::Path| -> io::Result<Vec<u16>> {
        let mut s: Vec<_> = p.as_os_str().encode_wide().collect();
        if s.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        s.push(0);
        Ok(s)
    };
    let a = path(from)?;
    let b = path(to)?;
    // SAFETY: both buffers contain terminated paths and remain alive for the call.
    if unsafe { MoveFileW(a.as_ptr(), b.as_ptr()) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(crate) fn local_parts(seconds: u64) -> [i32; 5] {
    unsafe extern "C" {
        fn _localtime64_s(tm: *mut i32, seconds: *const i64) -> i32;
    }
    let mut tm = [0i32; 9];
    let Ok(t) = i64::try_from(seconds) else {
        return [0; 5];
    };
    // SAFETY: the Windows CRT tm is nine ints and time64_t is signed 64-bit.
    if unsafe { _localtime64_s(tm.as_mut_ptr(), &t) } == 0 {
        [tm[5] + 1900, tm[4] + 1, tm[3], tm[2], tm[1]]
    } else {
        [0; 5]
    }
}
