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
    /// X10 has exactly three payload bytes and always reports cells,
    /// even if the last SGR-Pixels acknowledgement still says "set".
    CellMouse(Mouse),
    Paste(String),
    Truncated(String),
    PasteFailed,
    Focus(bool),
    Reply(String),
    Unknown,
}

pub(crate) const CLIPBOARD_LIMIT: usize = 32 * 1024 * 1024;
const PASTE_END: &[u8] = b"\x1b[201~";
const TRANSFER: &[u8] = b"\x1b]5113;";
const CSI_LIMIT: usize = 64;

/// After rejecting a packet, consume its entire tail. In particular, the
/// digits remaining in a long mouse report aren't ordinary text.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Discard {
    Csi,
    String,
    Transfer,
}

impl Discard {
    fn end(self, b: &[u8]) -> Option<usize> {
        if self == Self::Csi {
            // A new ESC ends a broken CSI and begins the next report.
            let i = b.iter().position(csi_end)?;
            Some(i + usize::from(b[i] != 27))
        } else {
            string_end(b, self == Self::Transfer).map(|(end, _)| end)
        }
    }
}

#[derive(Default)]
struct Control {
    discard: Option<Discard>,
    scanned: usize,
}

#[derive(Default)]
struct Paste {
    bytes: Vec<u8>,
    truncated: bool,
    failed: bool,
}

impl Paste {
    fn append(&mut self, input: &[u8]) {
        if self.failed || self.truncated {
            return;
        }
        let take = input.len().min(CLIPBOARD_LIMIT - self.bytes.len());
        let total = self.bytes.len() + take;
        // Keep large allocations independent of terminal read boundaries.
        // Doubling a nearly 32 MiB buffer can exceed the paste limit itself.
        let room = if total > self.bytes.capacity() && total >= 1024 * 1024 {
            let target = total.next_multiple_of(2 * 1024 * 1024);
            self.bytes.try_reserve_exact(target - self.bytes.len())
        } else {
            self.bytes.try_reserve(take)
        };
        if room.is_err() {
            // Discard the rest through the real terminator, including any
            // command keys. Do not replace a selection with a partial paste.
            self.bytes = Vec::new();
            self.failed = true;
            return;
        }
        self.bytes.extend_from_slice(&input[..take]);
        self.truncated = take < input.len();
    }

    fn finish(self) -> Key {
        if self.failed {
            return Key::PasteFailed;
        }
        let s = match String::from_utf8(self.bytes) {
            Ok(s) => s,
            Err(err) => match crate::encoding::try_lossy(err.as_bytes()) {
                Ok(text) => text,
                Err(_) => return Key::PasteFailed,
            },
        };
        if self.truncated {
            Key::Truncated(s)
        } else {
            Key::Paste(s)
        }
    }
}

#[derive(Default)]
pub struct Decoder {
    pending: Vec<u8>,
    paste: Option<Paste>,
    control: Control,
}

impl Decoder {
    pub fn transfer_prefix(&self) -> bool {
        self.pending.starts_with(TRANSFER) || self.control.discard == Some(Discard::Transfer)
    }
    pub fn waiting(&self) -> bool {
        self.control.discard.is_some() || !self.pending.is_empty() && self.paste.is_none()
    }
    /// A bare ESC and the prefixes of CSI 27 u or modifyOtherKeys can
    /// still be the cancellation key. Do not hold a result for unrelated
    /// mouse packets, a bracketed paste, or a long file-transfer reply.
    pub(crate) fn pending_escape(&self) -> bool {
        let b = self.pending.as_slice();
        self.paste.is_none()
            && self.control.discard.is_none()
            && !b.is_empty()
            && (b"\x1b[27".starts_with(b) || b.starts_with(b"\x1b[27"))
    }

    /// Only a lone Escape needs the short key delay. Once a packet has
    /// announced itself, give split reads and remote terminals time to
    /// finish it. The driver measures this independently of repaint timers.
    pub(crate) fn delay_ms(&self, transferring: bool) -> Option<u64> {
        if !self.waiting() {
            return None;
        }
        let b = self.pending.as_slice();
        Some(if self.transfer_prefix() {
            3000
        } else if b.starts_with(b"\x1b[<") || b.starts_with(b"\x1b[M") {
            1000
        } else if transferring
            || self.control.discard.is_some()
            || b.len() > 2
            || b.starts_with(b"\x1b[")
            || b.starts_with(b"\x1bO")
            || b.get(1).is_some_and(|c| !c.is_ascii())
            || b.first() != Some(&27)
        {
            250
        } else {
            25
        })
    }

    /// Finish a dead input stream. A read timeout is never enough to
    /// terminate bracketed paste: the next chunk could contain commands.
    pub fn finish(&mut self) -> Vec<Key> {
        let mut events = self.feed(&[], true);
        if let Some(mut paste) = self.paste.take() {
            paste.append(&self.pending);
            self.pending.clear();
            events.push(paste.finish());
        }
        events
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
                paste.append(&b[..n]);
                pos += n;
                if end.is_none() {
                    break;
                }
                pos += PASTE_END.len();
                events.push(self.paste.take().unwrap().finish());
                continue;
            }
            if let Some(discard) = self.control.discard {
                if let Some(n) = discard.end(b) {
                    pos += n;
                    self.control.discard = None;
                    continue;
                }
                pos = self.pending.len() - usize::from(!timeout && b.ends_with(b"\x1b"));
                break;
            }
            if b.starts_with(b"\x1b[200~") {
                pos += 6;
                self.paste = Some(Paste::default());
                continue;
            }
            let Some((key, n)) = decode(b, timeout, &mut self.control) else {
                break;
            };
            pos += n;
            events.push(key);
        }
        self.pending.drain(..pos);
        if timeout {
            self.control = Control::default();
        }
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

/// Return the consumed length and terminator length. OSC 5113 cannot
/// contain a raw escape. Leave it for the next key if it is not ST,
/// including while draining an over-limit packet.
fn string_end(b: &[u8], transfer: bool) -> Option<(usize, usize)> {
    for (i, &c) in b.iter().enumerate() {
        match c {
            7 => return Some((i + 1, 1)),
            27 => match b.get(i + 1)? {
                b'\\' => return Some((i + 2, 2)),
                _ if transfer => return Some((i, 0)),
                _ => {}
            },
            _ => {}
        }
    }
    None
}

fn csi_end(c: &u8) -> bool {
    *c == 27 || (0x40..=0x7e).contains(c)
}

impl Control {
    fn sequence(&mut self, b: &[u8], timeout: bool) -> Option<(Key, usize)> {
        if let Some(i) = b[2..].iter().position(csi_end) {
            let end = 2 + i;
            if b[end] == 27 {
                return Some((Key::Unknown, end));
            }
            let key = if i < CSI_LIMIT
                && let Ok(s) = std::str::from_utf8(&b[2..end])
            {
                csi(s, b[end])
            } else {
                Key::Unknown
            };
            return Some((key, end + 1));
        }
        if b.len() >= CSI_LIMIT + 2 {
            self.discard = Some(Discard::Csi);
            return Some((Key::Unknown, b.len()));
        }
        timeout.then(|| incomplete(b))
    }

    fn string(&mut self, b: &[u8], timeout: bool) -> Option<(Key, usize)> {
        let transfer = b.starts_with(TRANSFER);
        let limit = if transfer {
            TRANSFER.len() + crate::transfer::MAX_PAYLOAD
        } else {
            8192
        };
        // A 64 KiB reply can arrive a byte at a time. Only recheck a
        // trailing ESC, which could be the first half of ST.
        let start = std::mem::take(&mut self.scanned).max(2);
        if let Some((n, terminator)) = string_end(&b[start..], transfer) {
            let end = start + n;
            // Clipboard copy uses OSC 52 in the outbound direction only.
            // Unsolicited clipboard data is not a capability reply.
            if terminator == 0 || b.starts_with(b"\x1b]52;") {
                return Some((Key::Unknown, end));
            }
            let key = if end - terminator <= limit {
                let reply = String::from_utf8_lossy(&b[1..end]);
                let invalid_palette = reply.strip_prefix("]4;").is_some_and(|spec| {
                    crate::caps::palette_changes(spec.trim_end_matches(['\x1b', '\\', '\x07']))
                        .is_none()
                });
                if invalid_palette
                    || (reply.starts_with("_G") && crate::caps::kitty_reply(&reply).is_none())
                {
                    Key::Unknown
                } else {
                    Key::Reply(reply.into_owned())
                }
            } else {
                Key::Unknown
            };
            return Some((key, end));
        }
        if timeout {
            return Some(incomplete(b));
        }
        let scanned = b.len() - usize::from(b.ends_with(b"\x1b"));
        if scanned > limit {
            self.discard = Some(if transfer {
                Discard::Transfer
            } else {
                Discard::String
            });
            return Some((Key::Unknown, scanned));
        }
        self.scanned = scanned;
        None
    }
}

fn incomplete(b: &[u8]) -> (Key, usize) {
    let key = if b.len() == 2 {
        Key::Alt(b[1] as char)
    } else {
        Key::Unknown
    };
    (key, b.len())
}

fn decode(b: &[u8], timeout: bool, control: &mut Control) -> Option<(Key, usize)> {
    // An old-format mouse report may still be in flight when we restore
    // SGR. It has three raw bytes after the CSI final, even when those
    // bytes look like printable text. Never feed them to the document.
    if let Some(data) = b.strip_prefix(b"\x1b[M") {
        if let Some(i) = data.iter().take(3).position(|&c| c == 27) {
            return Some((Key::Unknown, i + 3));
        }
        let &[code, x, y, ..] = data else {
            return timeout.then_some((Key::Unknown, b.len()));
        };
        if code < 32 || x <= 32 || y <= 32 {
            return Some((Key::Unknown, 6));
        }
        let n = u32::from(code - 32);
        let event = mouse(n, usize::from(x - 33), usize::from(y - 33), n & 0xe3 != 3);
        return Some((Key::CellMouse(event), 6));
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
                b'[' | b'O' => return control.sequence(b, timeout),
                b']' | b'P' | b'_' => return control.string(b, timeout),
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
    if let Some(report) = s.strip_prefix('<') {
        // A malformed SGR mouse report is never a navigation key.
        let mut fields = report.split(';');
        let mut next = || fields.next()?.parse::<u32>().ok();
        let (Some(n @ 0..=255), Some(x), Some(y)) = (next(), next(), next()) else {
            return Key::Unknown;
        };
        if !matches!(final_byte, b'M' | b'm') || x == 0 || y == 0 || fields.next().is_some() {
            return Key::Unknown;
        }
        return Key::Mouse(mouse(n, x as usize - 1, y as usize - 1, final_byte == b'M'));
    }
    if s.starts_with(['?', '>', '=']) || final_byte == b't' {
        return Key::Reply(format!("[{s}{}", final_byte as char));
    }
    let mut parts = s.split(';');
    let number = |part: Option<&str>| part?.split(':').next()?.parse::<u32>().ok();
    let n = number(parts.next()).unwrap_or(0);
    let second = parts.next();
    let arg = number(second).unwrap_or(1);
    let m = Mods::from_bits(arg.saturating_sub(1));
    // An inherited keyboard mode can also send releases for function,
    // editing and navigation keys. Never execute them a second time.
    if second.is_some_and(|p| p.split(':').nth(1) == Some("3")) {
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
        _ => Key::Unknown,
    }
}

fn mouse(n: u32, x: usize, y: usize, pressed: bool) -> Mouse {
    let button = match n & 0xe3 {
        0 | 32 => Button::Left,
        1 | 33 => Button::Middle,
        2 | 34 => Button::Right,
        64 | 96 => Button::WheelUp,
        65 | 97 => Button::WheelDown,
        66 | 98 => Button::WheelLeft,
        67 | 99 => Button::WheelRight,
        128 => Button::Back,
        129 => Button::Forward,
        _ => Button::None,
    };
    Mouse {
        x,
        y,
        button,
        pressed,
        drag: n & 32 != 0,
        mods: Mods::from_bits(n >> 2),
        clicks: 1,
    }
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
        96 | 126 if m.ctrl && m.shift => Key::CtrlShift('`'),
        _ if m.ctrl && m.shift && c.is_ascii_alphabetic() => Key::CtrlShift(c.to_ascii_lowercase()),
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
    fn rejected_paste_discards_commands_until_the_end() {
        let mut d = Decoder::default();
        assert!(d.feed(b"\x1b[200~abc", false).is_empty());
        d.paste.as_mut().unwrap().failed = true;
        assert!(d.feed(b"\x11\x13\x1b[20", true).is_empty());
        assert_eq!(
            d.feed(b"1~x\x1b[200~\xff\xe2\x82\x1b[201~", false),
            [Key::PasteFailed, Key::Char('x'), Key::Paste("��".into())]
        );
    }
    #[test]
    fn slow_paste_waits_for_its_terminator_or_real_eof() {
        let mut d = Decoder::default();
        assert!(d.feed(b"\x1b[200~abc\x1b[", false).is_empty());
        assert!(d.feed(&[], true).is_empty());
        assert_eq!(d.delay_ms(false), None);
        assert_eq!(
            d.feed(b"201~x", false),
            [Key::Paste("abc".into()), Key::Char('x')]
        );
        assert!(d.feed(b"\x1b[200~abc\x1b[20", false).is_empty());
        assert_eq!(d.finish(), [Key::Paste("abc\x1b[20".into())]);
        assert!(d.finish().is_empty());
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
            ("\x1b[61;6u", Key::Ctrl('=')),
            ("\x1b[27;6;43~", Key::Ctrl('+')),
            ("\x1b[126;6u", Key::CtrlShift('`')),
            ("\x1b[115:83;6:2u", Key::CtrlShift('s')),
            ("\x1b[115:83;6:3u", Key::Unknown),
            ("\x1b[1;5:3A", Key::Unknown),
            ("\x1b[3;1:3~", Key::Unknown),
            ("\x1b[1;4:3P", Key::Unknown),
            ("\x1b[57414u", Key::Enter),
            ("\x1b[57417;2u", Key::Nav(Nav::Left, shift)),
            ("\x1b[1114112u", Key::Unknown),
        ] {
            assert_eq!(parse(s.as_bytes()), key, "{s:?}");
        }
    }

    fn fragments(bytes: &[u8], expected: &[Key]) {
        for width in [1, 2, 3, 5, 8, 16, 32, 63, 64, 512, 8192, bytes.len()] {
            let mut d = Decoder::default();
            let events: Vec<_> = bytes.chunks(width).flat_map(|s| d.feed(s, false)).collect();
            assert_eq!(events, expected, "chunk {width}");
            assert!(d.pending.is_empty() && !d.waiting() && d.paste.is_none());
        }
    }

    #[test]
    fn broken_reports_do_not_consume_the_next_escape_or_type_their_tail() {
        let motion = b"\x1b[<35;38;24M";
        let event = parse(motion);
        for start in [
            b"\x1b[<35;1;".as_slice(),
            b"\x1b[M",
            b"\x1b[MC",
            b"\x1b[MCF",
            format!("\x1b[<{}", "1".repeat(900)).as_bytes(),
        ] {
            fragments(
                &[start, motion, b"!"].concat(),
                &[Key::Unknown, event.clone(), Key::Char('!')],
            );
        }
        for b in [
            "\x1b[<0;2;3A",
            "\x1b[<0;2M",
            "\x1b[<;2;3M",
            "\x1b[<35;0;2m",
            "\x1b[<0;2;3;4M",
            "\x1b[<9999999999;2;3M",
            "\x1b[<4294967296;2;3m",
        ] {
            fragments(b.as_bytes(), &[Key::Unknown]);
        }
        let long = format!("\x1b[<35;{};12M?", "1".repeat(512));
        fragments(long.as_bytes(), &[Key::Unknown, Key::Char('?')]);
    }

    #[test]
    fn transfer_interruption_keeps_the_next_key_at_every_chunk_boundary() {
        let up = parse(b"\x1b[A");
        for n in [0, crate::transfer::MAX_PAYLOAD + 3] {
            let broken = format!("\x1b]5113;ac=status;st={}\x1b[A!", "a".repeat(n));
            fragments(
                broken.as_bytes(),
                &[Key::Unknown, up.clone(), Key::Char('!')],
            );
        }
        for end in ["\x07", "\x1b\\"] {
            let clipboard = format!("\x1b]52;c;aGk={end}z");
            fragments(clipboard.as_bytes(), &[Key::Unknown, Key::Char('z')]);
        }
    }

    #[test]
    fn reply_limits_and_split_terminators_are_exact() {
        for (intro, size) in [
            ("\x1b]", 8190),
            ("\x1b]5113;", crate::transfer::MAX_PAYLOAD),
        ] {
            let text = "q".repeat(size);
            for end in ["\x07", "\x1b\\"] {
                let good = format!("{intro}{text}{end}");
                fragments(
                    format!("a{good}b").as_bytes(),
                    &[
                        Key::Char('a'),
                        Key::Reply(good[1..].to_owned()),
                        Key::Char('b'),
                    ],
                );
                let bad = format!("{intro}{text}x{end}c");
                fragments(bad.as_bytes(), &[Key::Unknown, Key::Char('c')]);
            }
        }
    }

    #[test]
    fn stalled_replies_bound_memory_and_expire_even_without_pending_bytes() {
        let mut d = Decoder::default();
        for intro in ["\x1b_", "\x1bP", "\x1b]5113;", "\x1b[<35;"] {
            let input = format!("{intro}{}", "2".repeat(66000));
            assert_eq!(d.feed(input.as_bytes(), false), [Key::Unknown]);
            assert!(d.waiting());
            for _ in 0..10 {
                assert!(d.feed(&[b'0'; 8192], false).is_empty());
                assert!(d.pending.is_empty());
            }
            assert!(d.feed(&[], true).is_empty());
            assert!(!d.waiting());
            assert_eq!(d.feed(b"x", false), [Key::Char('x')]);
        }
    }
    #[test]
    fn legacy_mouse_payload_is_not_document_text_at_any_chunk_boundary() {
        // Real Ghostty reports after exiting pixel mode, then a click
        // and release. Compare with normal SGR input in cell coordinates.
        let input = b"\x1b[MCF-\x1b[MCH-\x1b[M $!\x1b[M#$!\x1b[MC\xdf\x90z";
        let mut expected = Decoder::default().feed(
            b"\x1b[<35;38;13M\x1b[<35;40;13M\x1b[<0;4;1M\x1b[<3;4;1m\x1b[<35;191;112Mz",
            false,
        );
        for key in &mut expected {
            if let Key::Mouse(m) = *key {
                *key = Key::CellMouse(m);
            }
        }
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
