//! A single native display owned by the IO thread. The wire clients use
//! process-global state, so a second owner must never reach their C API.
#[cfg(any(target_os = "linux", test))]
use crate::input::{Button, Mods, Mouse, Nav};
use crate::{dialog::Rect, formats::image::Image, input::Key};
use std::io;

pub const CELL: (usize, usize) = (10, 20);
pub const LIMIT: (usize, usize) = (4096, 2160);
pub enum Event {
    Input(Key),
    Expose,
    Disconnect,
    Idle,
}

#[cfg(any(target_os = "linux", test))]
fn key(code: i32, mods: Mods) -> Option<Key> {
    let nav = [
        Nav::Up,
        Nav::Down,
        Nav::Left,
        Nav::Right,
        Nav::Home,
        Nav::End,
        Nav::PageUp,
        Nav::PageDown,
        Nav::Delete,
        Nav::Insert,
    ];
    Some(match code {
        0x110001 if mods != Mods::default() => Key::ModEnter,
        0x110001 => Key::Enter,
        0x110002 => Key::Esc,
        0x110003 if mods.ctrl => Key::Ctrl('h'),
        0x110003 => Key::Backspace,
        0x110004 if mods.shift => Key::BackTab,
        0x110004 if mods.ctrl && !mods.alt => Key::CtrlTab,
        0x110004 => Key::Tab,
        0x110005..=0x11000e => Key::Nav(nav[(code - 0x110005) as usize], mods),
        0x110011..=0x11001c => Key::Function((code - 0x110010) as u8, mods),
        _ => {
            let c = char::from_u32(code as u32).filter(|c| !c.is_control())?;
            let lower = c.to_ascii_lowercase();
            if mods.ctrl && mods.shift && c.is_ascii_alphabetic() {
                Key::CtrlShift(lower)
            } else if mods.ctrl {
                Key::Ctrl(lower)
            } else if mods.alt {
                Key::Alt(lower)
            } else {
                Key::Char(c)
            }
        }
    })
}

#[cfg(any(target_os = "linux", test))]
fn decode([kind, a, b, c, mask]: [i32; 5]) -> Option<Event> {
    let mods = Mods::from_bits(mask as u32);
    let k = match kind {
        1 => key(a, mods)?,
        2..=4 => {
            let button = match (kind, a) {
                (4, 1) => Button::WheelUp,
                (4, -1) => Button::WheelDown,
                (4, 2) => Button::WheelLeft,
                (4, -2) => Button::WheelRight,
                (4, _) => return None,
                (_, 1) => Button::Left,
                (_, 2) => Button::Middle,
                (_, 3) => Button::Right,
                (3, 0) => Button::None,
                _ => return None,
            };
            // Button coordinates are signed 16-bit values in one word.
            // A pointer can leave the client area during a drag.
            let (x, y) = if kind == 2 {
                (i32::from(c as i16), c >> 16)
            } else {
                (b, c)
            };
            Key::Mouse(Mouse {
                x: x.clamp(0, 65535) as usize,
                y: y.clamp(0, 65535) as usize,
                button,
                pressed: match kind {
                    2 => b != 0,
                    3 => a != 0,
                    _ => true,
                },
                drag: kind == 3,
                mods,
                clicks: 1,
            })
        }
        5 | 6 => return Some(Event::Expose),
        7 => Key::Focus(a != 0),
        // The window manager's close button must respect unsaved changes.
        8 => Key::Ctrl('q'),
        _ => return None,
    };
    Some(Event::Input(k))
}

#[cfg(target_os = "linux")]
pub use linux::Window;
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        ffi::{CString, c_char},
        sync::{Mutex, MutexGuard},
    };

    unsafe extern "C" {
        fn cmedit_gui_open(w: i32, h: i32, title: *const c_char) -> i32;
        fn cmedit_gui_close();
        fn cmedit_gui_get_size(w: *mut i32, h: *mut i32);
        fn cmedit_gui_set_title(s: *const c_char);
        fn cmedit_gui_present_damage(
            p: *const u8,
            w: i32,
            h: i32,
            rects: *const i32,
            count: i32,
        ) -> i32;
        fn cmedit_gui_poll_event(timeout: i32, ev: *mut i32) -> i32;
    }
    static CLIENT: Mutex<()> = Mutex::new(());
    pub struct Window {
        _owner: MutexGuard<'static, ()>,
        title: String,
    }
    impl Window {
        pub fn open() -> io::Result<Self> {
            let owner = CLIENT
                .try_lock()
                .map_err(|_| io::Error::other("A window is already open"))?;
            // SAFETY: exclusive owner, static NUL-terminated UTF-8.
            if unsafe { cmedit_gui_open(1080, 720, c"CMeDit".as_ptr()) } == 0 {
                // SAFETY: release partial connections before unlocking.
                unsafe { cmedit_gui_close() };
                return Err(io::Error::other(
                    "--gui could not connect to a Wayland or X11 display",
                ));
            }
            Ok(Self {
                _owner: owner,
                title: String::new(),
            })
        }
        pub fn size(&self) -> (usize, usize) {
            let (mut w, mut h) = (0, 0);
            // SAFETY: the driver writes one integer to each pointer.
            unsafe {
                cmedit_gui_get_size(&mut w, &mut h);
            }
            (
                (w.max(1) as usize).min(LIMIT.0),
                (h.max(1) as usize).min(LIMIT.1),
            )
        }
        pub fn title(&mut self, s: &str) {
            let mut label = String::new();
            for c in s.chars().filter(|c| !c.is_control()) {
                if label.len() + c.len_utf8() > 159 {
                    break;
                }
                label.push(c);
            }
            if self.title != label {
                self.title = label;
                let c = CString::new(self.title.as_str()).unwrap();
                // SAFETY: C copies the title before returning.
                unsafe {
                    cmedit_gui_set_title(c.as_ptr());
                }
            }
        }
        pub fn poll(&mut self, timeout: i32) -> Event {
            let mut ev = [0; 5];
            // SAFETY: CmeditGuiEvent contains exactly five int32_t fields.
            match unsafe { cmedit_gui_poll_event(timeout, ev.as_mut_ptr()) } {
                r if r < 0 => Event::Disconnect,
                0 => Event::Idle,
                _ => decode(ev).unwrap_or(Event::Idle),
            }
        }
        pub fn present(&mut self, img: &Image, damage: &[Rect]) -> io::Result<bool> {
            let (w, h) = (img.width, img.height);
            let mut packed = [[0i32; 4]; 32];
            if w > LIMIT.0
                || h > LIMIT.1
                || img.pixels.len() != w * h
                || damage.is_empty()
                || damage.len() > packed.len()
            {
                return Err(io::Error::other("Invalid window surface"));
            }
            for (rect, dst) in damage.iter().zip(&mut packed) {
                if rect.w == 0
                    || rect.h == 0
                    || rect.x.saturating_add(rect.w) > w
                    || rect.y.saturating_add(rect.h) > h
                {
                    return Err(io::Error::other("Invalid window damage"));
                }
                *dst = [rect.x as i32, rect.y as i32, rect.w as i32, rect.h as i32];
            }
            // SAFETY: contiguous RGBA and integer slices. Every nonempty
            // rectangle lies within the frame and C copies the data inline.
            match unsafe {
                cmedit_gui_present_damage(
                    img.pixels.as_ptr().cast(),
                    w as i32,
                    h as i32,
                    packed.as_ptr().cast(),
                    damage.len() as i32,
                )
            } {
                0 => Ok(true),
                1 => Ok(false),
                _ => Err(io::Error::other("Window connection lost")),
            }
        }
    }
    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: owner is still held here and this runs exactly once.
            unsafe {
                cmedit_gui_close();
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub enum Window {}
#[cfg(not(target_os = "linux"))]
impl Window {
    pub fn open() -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "--gui requires Linux with Wayland or X11",
        ))
    }
    pub fn size(&self) -> (usize, usize) {
        match *self {}
    }
    pub fn title(&mut self, _: &str) {
        match *self {}
    }
    pub fn poll(&mut self, _: i32) -> Event {
        match *self {}
    }
    pub fn present(&mut self, _: &Image, _: &[Rect]) -> io::Result<bool> {
        match *self {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_keys_and_pixel_coordinates() {
        for (code, bits, want) in [
            ('Q' as i32, 4, Key::Ctrl('q')),
            ('S' as i32, 5, Key::CtrlShift('s')),
            ('T' as i32, 2, Key::Alt('t')),
            ('界' as i32, 0, Key::Char('界')),
            (0x110006, 3, Key::Nav(Nav::Down, Mods::from_bits(3))),
            (0x11001c, 0, Key::Function(12, Mods::default())),
            (0x110004, 1, Key::BackTab),
            (0x110004, 4, Key::CtrlTab),
            (0x110001, 2, Key::ModEnter),
        ] {
            assert_eq!(key(code, Mods::from_bits(bits)), Some(want));
        }
        assert!(key(0xd800, Mods::default()).is_none());
        assert!(matches!(
            decode([8, 0, 0, 0, 0]),
            Some(Event::Input(Key::Ctrl('q')))
        ));
        let Some(Event::Input(Key::Mouse(m))) = decode([2, 1, 1, (144 << 16) | 103, 4]) else {
            panic!()
        };
        assert_eq!(
            (m.button, m.x, m.y, m.pressed, m.mods.ctrl),
            (Button::Left, 103, 144, true, true)
        );
        let Some(Event::Input(Key::Mouse(m))) = decode([2, 1, 0, -1, 0]) else {
            panic!()
        };
        assert_eq!((m.x, m.y, m.pressed), (0, 0, false));
        let Some(Event::Input(Key::Mouse(m))) = decode([4, -2, 10, -40, 0]) else {
            panic!()
        };
        assert_eq!((m.button, m.x, m.y), (Button::WheelRight, 10, 0));
    }
}

#[cfg(test)]
#[path = "../../tests/original/gui_events.rs"]
pub(crate) mod original_gui_events;
