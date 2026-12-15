//! Incremental decoder. A timeout resolves bare Escape. EOF is delivered
//! separately by the driver, so malformed terminal input cannot mean quit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

impl Mods {
    pub(crate) fn from_bits(n: u32) -> Self {
        Self {
            shift: n & 1 != 0,
            alt: n & 2 != 0,
            ctrl: n & 4 != 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    Back,
    Forward,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mouse {
    pub x: usize,
    pub y: usize,
    pub button: Button,
    pub pressed: bool,
    pub drag: bool,
    pub mods: Mods,
    pub clicks: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    CtrlShift(char),
    Alt(char),
    Nav(Nav, Mods),
    Function(u8, Mods),
    Tab,
    BackTab,
    CtrlTab,
    Enter,
    ModEnter,
    Backspace,
    Esc,
    Mouse(Mouse),
    Paste(String),
    Truncated(String),
    Focus(bool),
    Reply(String),
    Unknown,
}

pub(crate) const CLIPBOARD_LIMIT: usize = 32 * 1024 * 1024;
const PASTE_END: &[u8] = b"\x1b[201~";

#[derive(Default)]
pub struct Decoder {
    pending: Vec<u8>,
    paste: Option<Vec<u8>>,
    truncated: bool,
    discarding: bool,
}

impl Decoder {
    pub fn transfer_prefix(&self) -> bool {
        self.pending.starts_with(b"\x1b]5113;")
    }
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty() && self.paste.is_none()
    }

    /// Drain every complete event in this batch, keeping only incomplete tails.
    pub fn feed(&mut self, data: &[u8], timeout: bool) -> Vec<Key> {
        let mut events = Vec::new();
        self.pending.extend_from_slice(data);
        let mut pos = 0;
        while pos < self.pending.len() {
            let b = &self.pending[pos..];
            if let Some(paste) = self.paste.as_mut() {
                let end = b.windows(PASTE_END.len()).position(|s| s == PASTE_END);
                let n = end.unwrap_or_else(|| b.len().saturating_sub(PASTE_END.len() - 1));
                let take = n.min(CLIPBOARD_LIMIT - paste.len());
                paste.extend_from_slice(&b[..take]);
                self.truncated |= take < n;
                pos += n;
                if end.is_none() {
                    break;
                }
                pos += PASTE_END.len();
                let bytes = self.paste.take().unwrap();
                let s = String::from_utf8(bytes)
                    .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
                events.push(if std::mem::take(&mut self.truncated) {
                    Key::Truncated(s)
                } else {
                    Key::Paste(s)
                });
                continue;
            }
            if self.discarding {
                if let Some(n) = string_end(b) {
                    pos += n;
                    self.discarding = false;
                    continue;
                }
                pos = self.pending.len() - usize::from(!timeout && b.ends_with(b"\x1b"));
                if timeout {
                    self.discarding = false
                }
                break;
            }
            if b.starts_with(b"\x1b[200~") {
                pos += 6;
                self.paste = Some(Vec::new());
                continue;
            }
            let limit = if b.starts_with(b"\x1b]5113;") {
                crate::transfer::MAX_PAYLOAD + 9
            } else {
                8192
            };
            if b.len() > limit
                && b[0] == 27
                && matches!(b[1], b']' | b'P' | b'_')
                && string_end(&b[2..limit]).is_none()
            {
                self.discarding = true;
                pos += 2;
                continue;
            }
            let Some((key, n)) = decode(b, timeout) else {
                break;
            };
            pos += n;
            events.push(key);
        }
        self.pending.drain(..pos);
        events
    }
}

fn utf8(b: &[u8], timeout: bool) -> Option<(char, usize)> {
    let n = match b[0] {
        0..=127 => 1,
        194..=223 => 2,
        224..=239 => 3,
        240..=244 => 4,
        _ => 1,
    };
    if b.len() < n && !timeout && b[1..].iter().all(|x| x & 0xc0 == 0x80) {
        return None;
    }
    Some(
        match b
            .get(..n)
            .and_then(|x| std::str::from_utf8(x).ok())
            .and_then(|s| s.chars().next())
        {
            Some(c) => (c, n),
            None => ('�', 1),
        },
    )
}

fn string_end(b: &[u8]) -> Option<usize> {
    for (i, &c) in b.iter().enumerate() {
        if c == 7 {
            return Some(i + 1);
        }
        if c == 27 && b.get(i + 1) == Some(&b'\\') {
            return Some(i + 2);
        }
    }
    None
}

fn decode(b: &[u8], timeout: bool) -> Option<(Key, usize)> {
    // An old-format mouse report may still be in flight when we restore
    // SGR. It has three raw bytes after the CSI final, even when those
    // bytes look like printable text. Never feed them to the document.
    if let Some(data) = b.strip_prefix(b"\x1b[M") {
        let &[code, x, y, ..] = data else {
            return timeout.then_some((Key::Unknown, b.len()));
        };
        if code < 32 || x <= 32 || y <= 32 {
            return Some((Key::Unknown, 6));
        }
        let n = u32::from(code - 32);
        return Some((
            mouse(n, usize::from(x - 33), usize::from(y - 33), n & 0xe3 != 3),
            6,
        ));
    }
    let key = match b[0] {
        0 => Key::Ctrl(' '),
        9 => Key::Tab,
        10 | 13 => Key::Enter,
        127 => Key::Backspace,
        1..=26 => Key::Ctrl((b[0] + 96) as char),
        28..=31 => Key::Ctrl((b[0] + 64) as char),
        27 => {
            if b.len() == 1 {
                return timeout.then_some((Key::Esc, 1));
            }
            match b[1] {
                27 => Key::Esc,
                b'[' | b'O' => {
                    if let Some(i) = b[2..]
                        .iter()
                        .take(64)
                        .position(|x| (0x40..=0x7e).contains(x))
                    {
                        let s = std::str::from_utf8(&b[2..2 + i]).unwrap_or("");
                        return Some((csi(s, b[2 + i]), 3 + i));
                    }
                    if b.len() >= 66 || timeout {
                        return Some((
                            if b.len() == 2 {
                                Key::Alt(b[1] as char)
                            } else {
                                Key::Unknown
                            },
                            b.len().min(66),
                        ));
                    }
                    return None;
                }
                b']' | b'P' | b'_' => {
                    if let Some(n) = string_end(&b[2..]) {
                        return Some((
                            Key::Reply(String::from_utf8_lossy(&b[1..2 + n]).into_owned()),
                            n + 2,
                        ));
                    }
                    return if timeout {
                        Some((
                            if b.len() == 2 {
                                Key::Alt(b[1] as char)
                            } else {
                                Key::Unknown
                            },
                            b.len(),
                        ))
                    } else {
                        None
                    };
                }
                8 | 127 => return Some((Key::Alt('\x7f'), 2)),
                1..=26 => return Some((Key::Alt((b[1] + 96) as char), 2)),
                _ => {
                    let (c, n) = utf8(&b[1..], timeout)?;
                    return Some((Key::Alt(c), n + 1));
                }
            }
        }
        _ => {
            let (c, n) = utf8(b, timeout)?;
            return Some((Key::Char(c), n));
        }
    };
    Some((key, 1))
}

fn csi(s: &str, final_byte: u8) -> Key {
    use Nav::*;
    if s.starts_with(['?', '>', '=']) || final_byte == b't' {
        return Key::Reply(format!("[{s}{}", final_byte as char));
    }
    let mut parts = s.trim_start_matches('<').split(';');
    let number = |part: Option<&str>| part?.split(':').next()?.parse::<u32>().ok();
    let n = number(parts.next()).unwrap_or(0);
    let second = parts.next();
    let arg = number(second).unwrap_or(1);
    let m = Mods::from_bits(arg.saturating_sub(1));
    if final_byte == b'u' && second.is_some_and(|p| p.ends_with(":3")) {
        return Key::Unknown;
    }
    let third = number(parts.next()).unwrap_or(0);
    match final_byte {
        b'A' => Key::Nav(Up, m),
        b'B' => Key::Nav(Down, m),
        b'C' => Key::Nav(Right, m),
        b'D' => Key::Nav(Left, m),
        b'H' => Key::Nav(Home, m),
        b'F' => Key::Nav(End, m),
        b'Z' => Key::BackTab,
        b'I' => Key::Focus(true),
        b'O' => Key::Focus(false),
        b'P'..=b'S' => Key::Function(final_byte - b'P' + 1, m),
        b'u' => modified(n, m),
        b'~' => match n {
            1 | 7 => Key::Nav(Home, m),
            4 | 8 => Key::Nav(End, m),
            2 => Key::Nav(Insert, m),
            3 => Key::Nav(Delete, m),
            5 => Key::Nav(PageUp, m),
            6 => Key::Nav(PageDown, m),
            11..=15 => Key::Function(n as u8 - 10, m),
            17..=21 => Key::Function(n as u8 - 11, m),
            23 | 24 => Key::Function(n as u8 - 12, m),
            27 => modified(third, m),
            _ => Key::Unknown,
        },
        b'M' | b'm' if s.starts_with('<') && arg > 0 && third > 0 => {
            mouse(n, arg as usize - 1, third as usize - 1, final_byte == b'M')
        }
        _ => Key::Unknown,
    }
}

fn mouse(n: u32, x: usize, y: usize, pressed: bool) -> Key {
    let button = match n & 0xe3 {
        0 | 32 => Button::Left,
        1 | 33 => Button::Middle,
        2 | 34 => Button::Right,
        64 => Button::WheelUp,
        65 => Button::WheelDown,
        66 => Button::WheelLeft,
        67 => Button::WheelRight,
        128 => Button::Back,
        129 => Button::Forward,
        _ => Button::None,
    };
    Key::Mouse(Mouse {
        x,
        y,
        button,
        pressed,
        drag: n & 32 != 0,
        mods: Mods::from_bits(n >> 2),
        clicks: 1,
    })
}

fn modified(mut n: u32, m: Mods) -> Key {
    use Nav::*;
    if (57399..=57416).contains(&n) {
        n = b"0123456789./*-+\r=,"[(n - 57399) as usize] as u32
    }
    if (57417..=57427).contains(&n) {
        return Key::Nav(
            [
                Left, Right, Up, Down, PageUp, PageDown, Home, End, Insert, Delete, Home,
            ][(n - 57417) as usize],
            m,
        );
    }
    let Some(c) = char::from_u32(n) else {
        return Key::Unknown;
    };
    match n {
        13 | 10 if m != Mods::default() => Key::ModEnter,
        13 | 10 => Key::Enter,
        9 if m.ctrl && !m.shift && !m.alt => Key::CtrlTab,
        9 if m.shift => Key::BackTab,
        9 => Key::Tab,
        27 => Key::Esc,
        8 | 127 if m.alt => Key::Alt('\x7f'),
        8 | 127 => Key::Backspace,
        32..=126 if m.ctrl && m.shift => Key::CtrlShift(if c == '~' {
            '`'
        } else {
            c.to_ascii_lowercase()
        }),
        32..=126 if m.ctrl => Key::Ctrl(c.to_ascii_lowercase()),
        32..=126 if m.alt => Key::Alt(if m.shift { c.to_ascii_uppercase() } else { c }),
        32.. => Key::Char(c),
        _ => Key::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(b: &[u8]) -> Key {
        Decoder::default().feed(b, true).remove(0)
    }
    #[test]
    fn reference_sequences() {
        let m = Mods::default();
        let shift = Mods { shift: true, ..m };
        let ctrl = Mods { ctrl: true, ..m };
        for (s, key) in [
            ("\x1b[A", Key::Nav(Nav::Up, m)),
            ("\x01", Key::Ctrl('a')),
            ("\x1b[1;5C", Key::Nav(Nav::Right, ctrl)),
            ("\x1b[1;2A", Key::Nav(Nav::Up, shift)),
            ("\x1b", Key::Esc),
            ("\r", Key::Enter),
            ("\x1b[3~", Key::Nav(Nav::Delete, m)),
            ("\x1b[H", Key::Nav(Nav::Home, m)),
            ("\x1b[7;2~", Key::Nav(Nav::Home, shift)),
            ("\x1b[8;2~", Key::Nav(Nav::End, shift)),
            ("\x1b[5;2~", Key::Nav(Nav::PageUp, shift)),
            ("€", Key::Char('€')),
            ("\x1b[27;5;13~", Key::ModEnter),
            ("\x1b[13;2u", Key::ModEnter),
            ("\x1b[13~", Key::Function(3, m)),
            ("\x1b[99~", Key::Unknown),
            ("\x1b[116;3u", Key::Alt('t')),
            ("\x1b[115;4u", Key::Alt('S')),
            ("\x1bS", Key::Alt('S')),
            ("\x1b[115;6u", Key::CtrlShift('s')),
            ("\x1b[57414u", Key::Enter),
            ("\x1b[57417;2u", Key::Nav(Nav::Left, shift)),
            ("\x1b[1114112u", Key::Unknown),
        ] {
            assert_eq!(parse(s.as_bytes()), key, "{s:?}");
        }
    }
    #[test]
    fn legacy_mouse_payload_is_not_document_text_at_any_chunk_boundary() {
        // Real Ghostty reports after exiting pixel mode, then a click
        // and release. Compare with normal SGR input in cell coordinates.
        let input = b"\x1b[MCF-\x1b[MCH-\x1b[M $!\x1b[M#$!\x1b[MC\xdf\x90z";
        let expected = Decoder::default().feed(
            b"\x1b[<35;38;13M\x1b[<35;40;13M\x1b[<0;4;1M\x1b[<3;4;1m\x1b[<35;191;112Mz",
            false,
        );
        for step in 1..=input.len() {
            let mut d = Decoder::default();
            let events: Vec<_> = input.chunks(step).flat_map(|b| d.feed(b, false)).collect();
            assert_eq!(events, expected, "chunk {step}");
            assert!(!d.waiting());
        }
        assert_eq!(Decoder::default().feed(b"\x1b[MCX", true), [Key::Unknown]);
        assert_eq!(
            Decoder::default().feed(b"\x1b[MC\0\xff", true),
            [Key::Unknown]
        );
        assert_eq!(
            Decoder::default().feed(b"\x1b[200~\x1b[MCF-\x1b[201~", false),
            [Key::Paste("\x1b[MCF-".into())]
        );
    }

    #[test]
    fn all_chunk_boundaries() {
        let s = "😀\x1b[200~p\n\x1b[A界\x1b[201~\x1b[<32;9;7M!\x1b]11;rgb:33/33/33\x1b\\x";
        let expected = Decoder::default().feed(s.as_bytes(), false);
        assert_eq!(expected.len(), 6);
        assert_eq!(expected[1], Key::Paste("p\n\x1b[A界".into()));
        for step in 1..s.len() {
            let mut d = Decoder::default();
            let keys = s
                .as_bytes()
                .chunks(step)
                .flat_map(|b| d.feed(b, false))
                .collect::<Vec<_>>();
            assert_eq!(keys, expected, "step={step}");
        }
    }
}
