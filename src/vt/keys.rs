//! Encode editor events for the child's active terminal modes.
use super::Vt;
use crate::input::{Button, Key, Mods, Mouse, Nav};
fn modifier(m: Mods) -> u8 {
    1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8
}
fn letter(c: char, m: Mods, ss3: bool) -> Vec<u8> {
    let n = modifier(m);
    if n == 1 {
        vec![27, if ss3 { b'O' } else { b'[' }, c as u8]
    } else {
        format!("\x1b[1;{n}{c}").into_bytes()
    }
}
fn numbered(i: usize, m: Mods, suffix: char) -> Vec<u8> {
    let n = modifier(m);
    if n == 1 {
        format!("\x1b[{i}{suffix}")
    } else {
        format!("\x1b[{i};{n}{suffix}")
    }
    .into_bytes()
}
fn unicode(c: char, mods: u8, flags: u8, text: bool) -> Vec<u8> {
    // Infer Shift only for reversible uppercase letters. Control keys
    // carry their own shift bit and fold ASCII only.
    let (code, mods, shifted) = if mods >= 5 {
        (
            c.to_ascii_lowercase(),
            mods,
            (mods == 6 && c.is_ascii_alphabetic()).then(|| c.to_ascii_uppercase()),
        )
    } else {
        let lower = c.to_lowercase().next().unwrap_or(c);
        if c.is_uppercase() && c != lower && lower.to_uppercase().eq([c]) {
            (lower, mods + 1, Some(c))
        } else {
            (c, mods, None)
        }
    };
    let mut v = format!("\x1b[{}", code as u32);
    if flags & 4 != 0
        && let Some(upper) = shifted
    {
        v.push(':');
        v.push_str(&(upper as u32).to_string());
    }
    if mods > 1 {
        v.push(';');
        v.push_str(&mods.to_string())
    }
    if text && flags & 16 != 0 {
        if mods == 1 {
            v.push(';')
        }
        v.push(';');
        v.push_str(&(c as u32).to_string())
    }
    v.push('u');
    v.into_bytes()
}
fn control(c: char) -> Vec<u8> {
    match c.to_ascii_lowercase() {
        'a'..='z' => vec![c.to_ascii_lowercase() as u8 - 96],
        '@' | ' ' | '2' => vec![0],
        '[' | '3' => vec![27],
        '\\' | '4' => vec![28],
        ']' | '5' => vec![29],
        '^' | '~' | '6' => vec![30],
        '_' | '/' | '7' => vec![31],
        '?' | '8' => vec![127],
        _ => c.to_string().into_bytes(),
    }
}
impl Vt {
    pub fn encode(&self, k: &Key) -> Vec<u8> {
        use Nav::*;
        let f = self.keyboard();
        let extended = f & 9 != 0;
        let all = f & 8 != 0;
        let app = self.modes.app_cursor && !extended;
        match *k {
            Key::Char(c) if all => unicode(c, 1, f, true),
            Key::Char(c) => c.to_string().into_bytes(),
            Key::Ctrl(c) if extended => unicode(c, 5, f, false),
            Key::CtrlShift(c) if extended => unicode(c, 6, f, false),
            Key::Ctrl(c) | Key::CtrlShift(c) => control(c),
            Key::Alt(c) if extended && (c as u32) < 32 => {
                unicode((c as u8 + 64) as char, 7, f, false)
            }
            Key::Alt(c) if extended => unicode(c, 3, f, false),
            Key::Alt(c) => format!("\x1b{c}").into_bytes(),
            Key::Enter if all => b"\x1b[13u".to_vec(),
            Key::ModEnter if extended => b"\x1b[13;2u".to_vec(),
            Key::Enter if self.modes.newline => b"\r\n".to_vec(),
            Key::Enter | Key::ModEnter => vec![13],
            Key::Esc if extended => b"\x1b[27u".to_vec(),
            Key::Esc => vec![27],
            Key::Backspace if all => b"\x1b[127u".to_vec(),
            Key::Backspace => vec![127],
            Key::Tab if all => b"\x1b[9u".to_vec(),
            Key::CtrlTab if extended => b"\x1b[9;5u".to_vec(),
            Key::BackTab if extended => b"\x1b[9;2u".to_vec(),
            Key::Tab | Key::CtrlTab => vec![9],
            Key::BackTab => b"\x1b[Z".to_vec(),
            Key::Nav(nav, m) => match nav {
                Up => letter('A', m, app),
                Down => letter('B', m, app),
                Right => letter('C', m, app),
                Left => letter('D', m, app),
                Home => letter('H', m, app),
                End => letter('F', m, app),
                Insert => numbered(2, m, '~'),
                Delete => numbered(3, m, '~'),
                PageUp => numbered(5, m, '~'),
                PageDown => numbered(6, m, '~'),
            },
            Key::Function(3, m) if extended => numbered(13, m, '~'),
            Key::Function(n @ 1..=4, m) => letter((b'O' + n) as char, m, !extended),
            Key::Function(n @ 5..=12, m) => {
                numbered([15, 17, 18, 19, 20, 21, 23, 24][n as usize - 5], m, '~')
            }
            Key::Function(n @ 13..=35, m) if extended => numbered(57363 + n as usize, m, 'u'),
            Key::Paste(ref s) | Key::Truncated(ref s) => self.paste(s),
            Key::Mouse(m) => self.mouse(m),
            _ => Vec::new(),
        }
    }
    pub fn paste(&self, s: &str) -> Vec<u8> {
        if self.modes.paste {
            let mut wire = String::with_capacity(s.len() + 12);
            wire.push_str("\x1b[200~");
            wire.extend(
                s.chars()
                    .filter(|&c| c != '\x1b' && !('\u{80}'..='\u{9f}').contains(&c)),
            );
            wire.push_str("\x1b[201~");
            wire.into_bytes()
        } else {
            s.replace('\n', "\r").into_bytes()
        }
    }
    pub fn mouse(&self, m: Mouse) -> Vec<u8> {
        self.mouse_at(m, None)
    }
    pub(crate) fn mouse_at(&self, m: Mouse, pixels: Option<(usize, usize)>) -> Vec<u8> {
        let mode = self.modes.mouse;
        if mode == 0
            || (mode == 9 && !m.pressed)
            || (m.pressed && !m.drag && m.button == Button::None)
            || m.drag && (mode < 1002 || mode != 1003 && m.button == Button::None)
        {
            return vec![];
        }
        let mut code = match m.button {
            Button::Left => 0,
            Button::Middle => 1,
            Button::Right => 2,
            Button::None => 3,
            Button::WheelUp => 64,
            Button::WheelDown => 65,
            Button::WheelLeft => 66,
            Button::WheelRight => 67,
            Button::Back => 128,
            Button::Forward => 129,
        };
        let (mut x, mut y) = (m.x.min(65534) + 1, m.y.min(65534) + 1);
        let sgr = self.modes.sgr_mouse || self.modes.pixel_mouse;
        let release = !m.pressed && !m.drag;
        if release && !sgr {
            code = 3
        }
        if mode != 9 {
            code += 4 * (modifier(m.mods) - 1)
        }
        if m.drag {
            code += 32
        }
        if self.modes.pixel_mouse
            && let Some((px, py)) = pixels
        {
            x = px + 1;
            y = py + 1;
        }
        if sgr {
            format!("\x1b[<{code};{x};{y}{}", if release { 'm' } else { 'M' }).into_bytes()
        } else if self.modes.mouse_encoding == 1015 {
            format!("\x1b[{};{x};{y}M", code + 32).into_bytes()
        } else if self.modes.mouse_encoding == 1005 && x <= 2015 && y <= 2015 {
            format!(
                "\x1b[M{}{}{}",
                (code + 32) as char,
                char::from_u32((x + 32) as u32).unwrap(),
                char::from_u32((y + 32) as u32).unwrap()
            )
            .into_bytes()
        } else if x <= 223 && y <= 223 {
            vec![27, b'[', b'M', code + 32, x as u8 + 32, y as u8 + 32]
        } else {
            vec![]
        }
    }
}
