//! Incremental ECMA-48 and UTF-8. Bound control strings separately from
//! printable input, including the ignored tail of an overlong sequence.
use super::{Cursor, Event, Paint, Vt};
use std::sync::Arc;
mod csi;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Escape,
    Charset(usize),
    Hash,
    Csi,
    IgnoreCsi,
    String(u8),
}
#[derive(Default)]
pub(super) struct Parser {
    state: State,
    params: Vec<u8>,
    c2: bool,
    utf: [u8; 4],
    used: usize,
    need: usize,
}
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(4096).collect()
}
pub(crate) fn percent_decode(path: &str, lossy: bool) -> Option<String> {
    let mut bytes = path.as_bytes();
    let mut out = Vec::new();
    while let Some((&b, tail)) = bytes.split_first() {
        bytes = tail;
        if b == b'%' {
            let digits = std::str::from_utf8(bytes.get(..2)?).ok()?;
            out.push(u8::from_str_radix(digits, 16).ok()?);
            bytes = &bytes[2..];
        } else {
            out.push(b)
        }
    }
    let path = match String::from_utf8(out) {
        Ok(s) => s,
        Err(err) if lossy => String::from_utf8_lossy(err.as_bytes()).into_owned(),
        Err(_) => return None,
    };
    (!path.chars().any(char::is_control)).then_some(path)
}

impl Vt {
    #[cfg(test)]
    pub(super) fn pending_string(&self) -> Option<(u8, &[u8])> {
        match self.parser.state {
            State::String(kind) => Some((kind, &self.parser.params)),
            _ => None,
        }
    }
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        // The host feeds bounded chunks. Coalesce repeated bells and cap
        // event count per batch even when every input byte is a command.
        for &b in bytes {
            self.byte(b)
        }
        self.pictures.finish(self.first());
        std::mem::take(&mut self.events)
    }
    fn event(&mut self, event: Event) {
        if self.events.len() < 2048 {
            self.events.push(event)
        }
    }
    pub(super) fn reply(&mut self, answer: impl Into<Vec<u8>>) {
        self.event(Event::Reply(answer.into()))
    }
    fn byte(&mut self, b: u8) {
        use State::*;
        let p = &mut self.parser;
        if p.used != 0 {
            let valid = (128..192).contains(&b)
                && (p.used != 1
                    || match p.utf[0] {
                        0xe0 => b >= 160,
                        0xed => b < 160,
                        0xf0 => b >= 144,
                        0xf4 => b < 144,
                        _ => true,
                    });
            if valid {
                p.utf[p.used] = b;
                p.used += 1;
                if p.used == p.need {
                    let ch = std::str::from_utf8(&p.utf[..p.used])
                        .ok()
                        .and_then(|s| s.chars().next())
                        .unwrap_or('�');
                    p.used = 0;
                    match ch {
                        '\u{9b}' => {
                            p.params.clear();
                            p.state = Csi
                        }
                        '\u{9d}' | '\u{90}' | '\u{9f}' | '\u{9e}' | '\u{98}' => {
                            p.params.clear();
                            p.state = String(match ch {
                                '\u{9d}' => b']',
                                '\u{90}' => b'P',
                                '\u{9e}' => b'^',
                                '\u{98}' => b'X',
                                _ => b'_',
                            });
                        }
                        '\u{84}' => self.index(true),
                        '\u{85}' => {
                            self.grid.cursor.x = 0;
                            self.index(true)
                        }
                        '\u{8d}' => self.index(false),
                        _ if ch.is_control() => (),
                        _ => self.print(ch),
                    }
                }
                return;
            }
            p.used = 0;
            self.print('�');
        }
        let p = &mut self.parser;
        if b == 24 || b == 26 {
            p.state = Ground;
            p.c2 = false;
            p.params.clear();
            if p.params.capacity() > 65536 {
                p.params = Vec::new();
            }
            self.last = None;
            return;
        }
        if let String(kind) = p.state {
            // ST may be ESC \ or the UTF-8 form of C1 ST, even across a
            // read boundary. Only OSC also ends at BEL. A fresh escape
            // finishes the string and starts the next command.
            let st = p.c2 && b == 0x9c;
            p.c2 = b == 0xc2;
            // A skipped OSC still ends at BEL, unlike an ignored APC/DCS.
            if (matches!(kind, b']' | 7) && b == 7) || b == 27 || st {
                p.state = if b == 27 { Escape } else { Ground };
                let mut s = std::mem::take(&mut p.params);
                if st && s.last() == Some(&0xc2) {
                    s.pop();
                }
                match kind {
                    b']' => self.osc(&std::string::String::from_utf8_lossy(&s), b == 7),
                    b'P' => {
                        if let Some(query) = s.strip_prefix(b"$q") {
                            self.status_string(query)
                        } else {
                            self.sixel(&s)
                        }
                    }
                    b'_' => self.kitty(&s),
                    _ => {}
                }
                if s.capacity() <= 65536 {
                    s.clear();
                    self.parser.params = s;
                }
            } else if kind == b']' {
                let cap = if p.params.starts_with(b"52;") {
                    1 << 20
                } else {
                    64 << 10
                };
                if p.params.len() < cap {
                    p.params.push(b);
                } else {
                    p.params = Vec::new();
                    p.state = String(7);
                }
            } else if matches!(kind, b'P' | b'_') {
                let limit = if self.graphics && self.cell_size.is_some() {
                    super::graphics::STRING_LIMIT
                } else if kind == b'P' {
                    16
                } else {
                    0
                };
                if p.params.len() >= limit {
                    // Ignore the entire overlong packet through ST. In
                    // particular, never interpret the first 32 MiB alone.
                    p.params = Vec::new();
                    p.state = String(0);
                    if kind == b'_' {
                        self.pictures.abort_upload();
                    }
                } else {
                    p.params.push(b);
                }
            }
            return;
        }
        if b == 27 {
            p.state = Escape;
            p.params.clear();
            return;
        }
        if b < 32 || b == 127 {
            if b != 0 && b != 127 {
                self.last = None
            }
            match b {
                7 if !matches!(self.events.last(), Some(Event::Bell)) => self.event(Event::Bell),
                8 => {
                    self.grid.cursor.x = self.grid.cursor.x.saturating_sub(1);
                    self.grid.pending = false
                }
                9 => self.tab(1, true),
                10..=12 => self.linefeed(),
                13 => {
                    self.grid.cursor.x = 0;
                    self.grid.pending = false
                }
                14 | 15 => self.grid.cursor.g1 = b == 14,
                _ => {}
            }
            return;
        }
        match p.state {
            Ground => match b {
                32..=126 => self.print(b as char),
                194..=244 => {
                    p.used = 1;
                    p.utf[0] = b;
                    p.need = if b < 224 {
                        2
                    } else if b < 240 {
                        3
                    } else {
                        4
                    }
                }
                _ => self.print('�'),
            },
            Escape => {
                p.state = Ground;
                if b != b'[' {
                    self.last = None
                }
                match b {
                    b'[' => p.state = Csi,
                    b']' | b'P' | b'_' | b'^' | b'X' => p.state = String(b),
                    b'(' | b')' | b'*' | b'+' => p.state = Charset((b - b'(') as usize),
                    b'%' => p.state = Charset(4),
                    b'#' => p.state = Hash,
                    b'=' | b'>' => self.modes.app_keypad = b == b'=',
                    b'D' => self.index(true),
                    b'M' => self.index(false),
                    b'E' => {
                        self.grid.cursor.x = 0;
                        self.index(true)
                    }
                    b'7' => self.grid.save(),
                    b'8' => self.grid.restore(),
                    b'H' => self.tabs[self.grid.cursor.x] = true,
                    b'Z' => self.primary_attributes(),
                    b'c' => {
                        let mut fresh = Self::new(self.rows(), self.cols(), self.history.cap);
                        fresh.title = std::mem::take(&mut self.title);
                        fresh.events = std::mem::take(&mut self.events);
                        self.pictures.reset();
                        fresh.pictures = std::mem::take(&mut self.pictures);
                        fresh.set_host(self.cell_size, self.graphics);
                        fresh.foreground = self.foreground;
                        fresh.background = self.background;
                        *self = fresh
                    }
                    _ => {}
                }
            }
            Charset(bank) => {
                p.state = Ground;
                if bank < 2 {
                    self.grid.cursor.charset[bank] = b == b'0'
                }
            }
            Hash => {
                p.state = Ground;
                if b == b'8' {
                    self.grid.pending = false;
                    for row in &mut self.grid.rows {
                        row.wrapped = None;
                        row.cells
                            .fill(super::Glyph::new('E', Paint::default(), &None))
                    }
                }
            }
            Csi | IgnoreCsi => {
                if (0x40..=0x7e).contains(&b) {
                    let accept = p.state == Csi;
                    p.state = Ground;
                    if accept {
                        let mut s = std::mem::take(&mut p.params);
                        if let Ok(s) = std::str::from_utf8(&s) {
                            self.csi(s, b)
                        }
                        s.clear();
                        self.parser.params = s;
                    }
                    self.last = None;
                } else if p.params.len() < 256 && b < 128 {
                    p.params.push(b)
                } else {
                    p.state = IgnoreCsi
                }
            }
            _ => unreachable!(),
        }
    }
    fn tab(&mut self, n: usize, forward: bool) {
        let mut x = self.grid.cursor.x;
        for _ in 0..n.min(self.cols()) {
            if forward {
                if x + 1 == self.cols() {
                    break;
                }
                x += 1;
                while x + 1 < self.cols() && !self.tabs[x] {
                    x += 1
                }
            } else {
                if x == 0 {
                    break;
                }
                x -= 1;
                while x != 0 && !self.tabs[x] {
                    x -= 1
                }
            }
        }
        self.grid.cursor.x = x;
    }
    fn primary_attributes(&mut self) {
        self.reply(if self.graphics_cell().is_some() {
            "\x1b[?62;4;22c"
        } else {
            "\x1b[?62;22c"
        })
    }
    fn status_string(&mut self, query: &[u8]) {
        let result = match query {
            b"r" => format!("{};{}r", self.grid.top + 1, self.grid.bottom + 1),
            b" q" => format!("{} q", self.shape),
            b"\"p" => "62;1\"p".into(),
            b"m" if self.grid.cursor.paint == Paint::default() => "0m".into(),
            _ => return self.reply("\x1bP0$r\x1b\\"),
        };
        self.reply(format!("\x1bP1$r{result}\x1b\\"));
    }
    fn osc(&mut self, s: &str, bel: bool) {
        let (op, body) = s.split_once(';').unwrap_or((s, ""));
        let end = if bel { "\x07" } else { "\x1b\\" };
        match op {
            "0" | "2" => self.title = clean(body),
            "7" => {
                if let Some((host, path)) =
                    body.strip_prefix("file://").and_then(|s| s.split_once('/'))
                    && let Some(path) = percent_decode(path, false)
                {
                    self.event(Event::Cwd(clean(host), format!("/{path}")))
                }
            }
            "8" => {
                // Reject malformed links rather than stripping controls and
                // turning the result into a different clickable address.
                self.link = body.split_once(';').and_then(|(_, uri)| {
                    let (scheme, _) = uri.split_once(':')?;
                    (uri.len() <= 2048
                        && !uri.contains(char::is_control)
                        && ["http", "https", "file", "mailto"]
                            .iter()
                            .any(|s| scheme.eq_ignore_ascii_case(s)))
                    .then(|| Arc::from(uri))
                });
            }
            // ConEmu uses a numeric first field for progress reports.
            "9" if body
                .bytes()
                .take_while(|&b| b != b';')
                .all(|b| b.is_ascii_digit()) => {}
            "9" => self.event(Event::Notify(String::new(), clean(body))),
            "777" => {
                if let Some((title, message)) =
                    body.strip_prefix("notify;").and_then(|s| s.split_once(';'))
                {
                    self.event(Event::Notify(clean(title), clean(message)))
                }
            }
            "52" => {
                // The standalone emulator exposes a typed event. The editor
                // discards it and never grants a child host clipboard access.
                if let Some((_, data)) = body.split_once(';')
                    && !data.is_empty()
                    && let Some(bytes) = crate::encoding::decode64(data)
                    && let Ok(text) = String::from_utf8(bytes)
                {
                    self.event(Event::Clipboard(text))
                }
            }
            "112" => self.cursor_color = None,
            "22" if body != "?__current__" => {
                self.pointer.clear();
                if body.len() <= 32
                    && body
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                {
                    self.pointer.push_str(body);
                }
            }
            "10" | "11" | "12" => {
                for (i, part) in body.split(';').take(3).enumerate() {
                    let n = op.parse::<usize>().unwrap() + i;
                    if n == 12
                        && let Some(color) = crate::caps::osc_color(part)
                    {
                        self.cursor_color = Some(color);
                    }
                    if n > 12 || part != "?" {
                        continue;
                    }
                    let rgb = match (n, self.cursor_color) {
                        (11, _) => self.background,
                        (12, Some([r, g, b])) => u32::from_be_bytes([0, r, g, b]),
                        _ => self.foreground,
                    };
                    let (r, g, b) = ((rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255);
                    self.reply(format!(
                        "\x1b]{n};rgb:{:04x}/{:04x}/{:04x}{end}",
                        r * 257,
                        g * 257,
                        b * 257
                    ))
                }
            }
            "133" | "633" if !self.alternate => {
                let (kind, value) = body.split_once(';').unwrap_or((body, ""));
                if matches!(kind, "A" | "B" | "C" | "D" | "E" | "P") {
                    self.event(Event::Mark {
                        line: self.live_top() + self.grid.cursor.y,
                        col: self.grid.cursor.x,
                        kind: kind.chars().next().unwrap(),
                        value: clean(value),
                    })
                }
            }
            // In particular, an untrusted program may not query the host
            // clipboard or inject a string into the outer terminal.
            _ => {}
        }
    }
}
