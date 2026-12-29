//! Windows Unicode clipboard. After a successful SetClipboardData the system
//! owns the movable allocation. No pointer outlives its lock.
use crate::input::CLIPBOARD_LIMIT as LIMIT;
use std::ffi::c_void;
type Handle = *mut c_void;
const UNICODE: u32 = 13;
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
    fn OpenClipboard(owner: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn GetClipboardData(format: u32) -> Handle;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, memory: Handle) -> Handle;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetConsoleWindow() -> Handle;
    fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    fn GlobalSize(h: Handle) -> usize;
    fn GlobalFree(h: Handle) -> Handle;
    fn GlobalLock(h: Handle) -> *mut c_void;
    fn GlobalUnlock(h: Handle) -> i32;
}
struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: created only after a successful OpenClipboard.
        unsafe {
            CloseClipboard();
        }
    }
}
pub(super) fn copy_png(data: &[u8]) -> bool {
    // SAFETY: the format name is NUL terminated, the movable block is at
    // least data.len() bytes, and a successful handoff transfers ownership.
    unsafe {
        let format = RegisterClipboardFormatW([80, 78, 71, 0].as_ptr());
        let owner = GetConsoleWindow();
        if format == 0 || owner.is_null() || data.is_empty() || OpenClipboard(owner) == 0 {
            return false;
        }
        let _guard = Open;
        let h = GlobalAlloc(2, data.len());
        if h.is_null() {
            return false;
        }
        let dest = GlobalLock(h).cast::<u8>();
        if !dest.is_null() {
            dest.copy_from_nonoverlapping(data.as_ptr(), data.len());
            GlobalUnlock(h);
            if EmptyClipboard() != 0 && !SetClipboardData(format, h).is_null() {
                return true;
            }
        }
        GlobalFree(h);
        false
    }
}

pub(super) fn run(input: Option<&str>) -> Option<String> {
    // SAFETY: Open owns exclusive clipboard access in this scope. Handles,
    // allocation sizes and lock results are checked before copying.
    unsafe {
        let owner = GetConsoleWindow();
        if (input.is_some() && owner.is_null()) || OpenClipboard(owner) == 0 {
            return None;
        }
        let _guard = Open;
        if let Some(text) = input {
            if text.len() > LIMIT {
                return None;
            }
            let data: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let h = GlobalAlloc(2, data.len() * 2);
            if h.is_null() {
                return None;
            }
            let p = GlobalLock(h).cast::<u16>();
            if !p.is_null() {
                p.copy_from_nonoverlapping(data.as_ptr(), data.len());
                GlobalUnlock(h);
                if EmptyClipboard() != 0 && !SetClipboardData(UNICODE, h).is_null() {
                    return Some(String::new());
                }
            }
            GlobalFree(h);
            return None;
        }
        let h = GetClipboardData(UNICODE);
        if h.is_null() {
            return None;
        }
        let n = GlobalSize(h) / 2;
        if n == 0 || n > LIMIT + 1 {
            return None;
        }
        let p = GlobalLock(h).cast::<u16>();
        if p.is_null() {
            return None;
        }
        let data = std::slice::from_raw_parts(p, n);
        let text = data
            .iter()
            .position(|&c| c == 0)
            .and_then(|end| String::from_utf16(&data[..end]).ok());
        GlobalUnlock(h);
        text.filter(|v| v.len() <= LIMIT)
    }
}
