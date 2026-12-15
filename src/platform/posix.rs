use super::Input;
use std::{
    io,
    os::{fd::AsRawFd, raw::c_int, unix::net::UnixDatagram},
    sync::Arc,
    sync::atomic::{AtomicBool, Ordering},
};

unsafe extern "C" {
    fn cm_raw(wake: c_int) -> c_int;
    fn cm_restore();
    fn cm_size(rows: *mut c_int, cols: *mut c_int, width: *mut c_int, height: *mut c_int) -> c_int;
    fn cm_read(buf: *mut u8, len: c_int, timeout_ms: c_int) -> c_int;
}

static ACTIVE: AtomicBool = AtomicBool::new(false);

pub struct Raw {
    wake: Option<(UnixDatagram, Arc<UnixDatagram>)>,
}
fn wake_pair() -> io::Result<(UnixDatagram, Arc<UnixDatagram>)> {
    let (read, write) = UnixDatagram::pair()?;
    read.set_nonblocking(true)?;
    write.set_nonblocking(true)?;
    Ok((read, Arc::new(write)))
}
impl Raw {
    pub fn enter() -> io::Result<Self> {
        if ACTIVE.swap(true, Ordering::AcqRel) {
            return Err(io::Error::other("Terminal already active"));
        }
        let wake = wake_pair().ok();
        let fd = wake.as_ref().map_or(-1, |(_, tx)| tx.as_raw_fd());
        // SAFETY: only one owner can save or restore the process-wide mode.
        // cm_restore detaches the handler before the socket is dropped.
        if unsafe { cm_raw(fd) } < 0 {
            ACTIVE.store(false, Ordering::Release);
            return Err(io::Error::last_os_error());
        }
        Ok(Self { wake })
    }
    pub(super) fn receiver(&self) -> Option<&UnixDatagram> {
        self.wake.as_ref().map(|(rx, _)| rx)
    }
    pub(super) fn notifier(&self) -> Option<crate::jobs::Notify> {
        let tx = self.wake.as_ref()?.1.clone();
        Some(Arc::new(move || {
            let _ = tx.send(&[1]);
        }))
    }
    pub fn size(&self) -> io::Result<(usize, usize, usize, usize)> {
        let (mut rows, mut cols, mut width, mut height) = (0, 0, 0, 0);
        // SAFETY: cm_size only writes these four integers during the call.
        if unsafe { cm_size(&mut rows, &mut cols, &mut width, &mut height) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok((
                rows as usize,
                cols as usize,
                width as usize,
                height as usize,
            ))
        }
    }
    pub fn read(&self, data: &mut [u8], timeout_ms: i32) -> io::Result<Input> {
        let len = data.len().min(i32::MAX as usize) as i32;
        // SAFETY: the pointer is writable for len bytes and never retained.
        match unsafe { cm_read(data.as_mut_ptr(), len, timeout_ms) } {
            -2 => Ok(Input::Eof),
            0 => Ok(Input::Timeout),
            n if n > 0 => Ok(Input::Bytes(n as usize)),
            _ => Err(io::Error::last_os_error()),
        }
    }
}
impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: successful enter saved the original state, and we own it.
        unsafe { cm_restore() };
        ACTIVE.store(false, Ordering::Release);
    }
}

pub(crate) fn rename_new(from: &std::path::Path, to: &std::path::Path) -> io::Result<()> {
    use std::{
        ffi::{CString, c_char},
        os::unix::ffi::OsStrExt,
    };
    unsafe extern "C" {
        fn cm_rename_new(from: *const c_char, to: *const c_char) -> c_int;
    }
    let a = CString::new(from.as_os_str().as_bytes())?;
    let b = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both names are terminated strings, borrowed only for this call.
    if unsafe { cm_rename_new(a.as_ptr(), b.as_ptr()) } < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(crate) fn local_parts(seconds: u64) -> [i32; 5] {
    unsafe extern "C" {
        fn cm_local_parts(seconds: u64, parts: *mut i32) -> i32;
    }
    let mut parts = [0; 5];
    // SAFETY: cm_local_parts fills exactly five C integers on success.
    unsafe {
        cm_local_parts(seconds, parts.as_mut_ptr());
    }
    parts
}
