use super::{Cursor, Vt};

impl Vt {
    fn mode(&self, dec: bool, n: usize) -> Option<bool> {
        if !dec {
            return match n {
                4 => Some(self.modes.insert),
                20 => Some(self.modes.newline),
                _ => None,
            };
        }
        Some(match n {
            1 => self.modes.app_cursor,
            5 => self.modes.reverse,
            6 => self.grid.cursor.origin,
            7 => !self.grid.cursor.no_wrap,
            12 => self.shape % 2 == 1,
            25 => !self.modes.hidden,
            66 => self.modes.app_keypad,
            80 if self.graphics_cell().is_some() => self.modes.sixel_display,
            8452 if self.graphics_cell().is_some() => self.modes.sixel_right,
            47 | 1047 | 1049 => self.alternate,
            9 | 1000 | 1002 | 1003 => self.modes.mouse == n,
            1004 => self.modes.focus,
            1005 | 1006 | 1015 => self.modes.mouse_encoding == n,
            1016 if self.cell_size.is_some() => self.modes.pixel_mouse,
            2004 => self.modes.paste,
            2026 => self.modes.sync,
            _ => return None,
        })
    }
    fn set_mode(&mut self, dec: bool, n: usize, on: bool) {
        if !dec {
            match n {
                4 => self.modes.insert = on,
                20 => self.modes.newline = on,
                _ => {}
            }
            return;
        }
        match n {
            1 => self.modes.app_cursor = on,
            5 => self.modes.reverse = on,
            6 => {
                self.grid.cursor.origin = on;
                self.grid.cup(0, 0)
            }
            7 => self.grid.cursor.no_wrap = !on,
            12 => self.shape = self.shape.saturating_sub(1) / 2 * 2 + if on { 1 } else { 2 },
            25 => self.modes.hidden = !on,
            66 => self.modes.app_keypad = on,
            80 => self.modes.sixel_display = on,
            8452 => self.modes.sixel_right = on,
            47 | 1047 => self.switch(on, n == 1047 && !on),
            1048 => {
                if on {
                    self.grid.save()
                } else {
                    self.grid.restore()
                }
            }
            1049 => {
                if on {
                    self.grid.save();
                    self.switch(true, true)
                } else {
                    self.switch(false, false);
                    self.grid.restore()
                }
            }
            9 | 1000 | 1002 | 1003 => self.modes.mouse = if on { n } else { 0 },
            1004 => self.modes.focus = on,
            1005 | 1006 | 1015 | 1016 if n != 1016 || !on || self.cell_size.is_some() => {
                self.modes.mouse_encoding = if on { n } else { 0 };
                self.modes.sgr_mouse = on && n == 1006;
                self.modes.pixel_mouse = on && n == 1016;
            }
            2004 => self.modes.paste = on,
            2026 => self.modes.sync = on,
            _ => {}
        }
    }
    pub(super) fn csi(&mut self, s: &str, b: u8) {
        let p = match s.as_bytes().first() {
            Some(c @ (b'?' | b'=' | b'>' | b'<')) => *c,
            _ => 0,
        };
        let raw = if p == 0 { s } else { &s[1..] };
        let args = raw.trim_end_matches([' ', '!', '$']);
        let num = |v: &str| {
            v.parse::<u32>()
                .unwrap_or(if v.is_empty() { 0 } else { 65535 })
                .min(65535) as usize
        };
        let mut iter = args.split(';');
        let a = num(iter.next().unwrap_or(""));
        let n = a.max(1);
        let second = num(iter.next().unwrap_or(""));
        let Cursor { x, y, paint, .. } = self.grid.cursor;
        let (h, w) = (self.rows(), self.cols());
        let blank = paint.blank();
        if b == b'p' && s.ends_with('$') {
            let mode = match self.mode(p == b'?', a) {
                None => 0,
                Some(true) => 1,
                Some(false) => 2,
            };
            let prefix = if p == b'?' { "?" } else { "" };
            self.reply(format!("\x1b[{prefix}{a};{mode}$y"));
            return;
        }
        if b == b'h' || b == b'l' {
            if p == 0 || p == b'?' {
                for arg in args.split(';') {
                    self.set_mode(p == b'?', num(arg), b == b'h')
                }
            }
            return;
        }
        match (p, b) {
            (0, b'c') if a == 0 => self.primary_attributes(),
            (b'?', b'S') => {
                if let Some((cw, ch)) = self.graphics_cell() {
                    let result = match (a, second) {
                        (1, 1..=4) => "0;1024".into(),
                        (2, 1..=4) => format!("0;{};{}", (w * cw).min(4096), (h * ch).min(4096)),
                        (_, 1..=4) => "1;0".into(),
                        _ => "2;0".into(),
                    };
                    self.reply(format!("\x1b[?{a};{result}S"));
                }
            }
            (b'>', b'c') if a == 0 => self.reply("\x1b[>1;10;0c"),
            (b'>', b'q') if a == 0 => self.reply("\x1bP>|cmedit(0046)\x1b\\"),
            (0, b'n') if a == 5 => self.reply("\x1b[0n"),
            (0 | b'?', b'n') if a == 6 => {
                let prefix = if p == b'?' { "?" } else { "" };
                let row = if self.grid.cursor.origin {
                    y.saturating_sub(self.grid.top)
                } else {
                    y
                };
                self.reply(format!("\x1b[{prefix}{};{}R", row + 1, x + 1));
            }
            (b'?', b'u') => self.reply(format!("\x1b[?{}u", self.keyboard())),
            (b'>', b'u') => {
                let k = &mut self.grid.keyboard;
                // Keep 16 saved states plus the active flags per screen.
                if k.len() >= 17 {
                    k.remove(0);
                }
                k.push(a as u8 & 29)
            }
            (b'<', b'u') => {
                let k = &mut self.grid.keyboard;
                k.truncate(k.len().saturating_sub(n));
                if k.is_empty() {
                    k.push(0);
                }
            }
            (b'=', b'u') => {
                let k = self.grid.keyboard.last_mut().unwrap();
                let bits = a as u8 & 29;
                *k = match second {
                    2 => *k | bits,
                    3 => *k & !bits,
                    _ => bits,
                }
            }
            (0, b't') => match a {
                18 => self.reply(format!("\x1b[8;{h};{w}t")),
                14 | 16 => {
                    if let Some((cw, ch)) = self.cell_size {
                        if a == 16 {
                            self.reply(format!("\x1b[6;{ch};{cw}t"))
                        } else {
                            self.reply(format!("\x1b[4;{};{}t", h * ch, w * cw))
                        }
                    }
                }
                22 if second != 1 && self.titles.len() < 16 => self.titles.push(self.title.clone()),
                23 if second != 1 => {
                    if let Some(label) = self.titles.pop() {
                        self.title = label
                    }
                }
                _ => {}
            },
            (0, b'm') => self.grid.cursor.paint.apply(raw),
            (0, b'H' | b'f') => self.grid.cup(second.saturating_sub(1), n - 1),
            (0, b'A' | b'B' | b'E' | b'F') => {
                self.grid.vert(n, b == b'B' || b == b'E');
                if matches!(b, b'E' | b'F') {
                    self.grid.cursor.x = 0
                }
            }
            (0, b'C' | b'a') => self.grid.place(x + n, y),
            (0, b'D') => self.grid.place(x.saturating_sub(n), y),
            (0, b'G' | b'`') => self.grid.place(n - 1, y),
            (0, b'd') => self.grid.cup(x, n - 1),
            (0, b'e') => self.grid.place(x, y + n),
            (0, b'I' | b'Z') => self.tab(n, b == b'I'),
            (0, b'g') => match a {
                0 => self.tabs[x] = false,
                3 => self.tabs.fill(false),
                _ => {}
            },
            (0, b'K') if a <= 2 => {
                self.grid.pending = false;
                let (lo, hi) = match a {
                    0 => (x, w),
                    1 => (0, x + 1),
                    _ => (0, w),
                };
                self.erase_picture(y, lo, hi);
                self.grid.rows[y].erase(lo, hi, blank);
            }
            (0, b'J') if a == 3 => {
                self.history.clear();
                self.clear_pictures(true);
            }
            (0, b'J') if a <= 2 => {
                self.grid.pending = false;
                let (start, end) = match a {
                    0 => {
                        self.erase_picture(y, x, w);
                        self.grid.rows[y].erase(x, w, blank);
                        (y + 1, h)
                    }
                    1 => {
                        self.erase_picture(y, 0, x + 1);
                        self.grid.rows[y].erase(0, x + 1, blank);
                        (0, y)
                    }
                    _ => (0, h),
                };
                if a == 2 {
                    self.clear_pictures(false);
                } else {
                    for row in start..end {
                        self.erase_picture(row, 0, w);
                    }
                }
                for row in &mut self.grid.rows[start..end] {
                    row.clear(blank)
                }
            }
            (0, b'X') => {
                self.grid.pending = false;
                self.erase_picture(y, x, (x + n).min(w));
                self.grid.rows[y].erase(x, (x + n).min(w), blank)
            }
            (0, b'@' | b'P') => {
                self.grid.pending = false;
                self.erase_picture(y, x, w);
                self.grid.rows[y].shift(x, n, b == b'@', blank)
            }
            (0, b'L' | b'M') if (self.grid.top..=self.grid.bottom).contains(&y) => {
                self.scroll(y, n, b == b'M', false);
                self.grid.pending = false;
                self.grid.cursor.x = 0
            }
            (0, b'S') => self.scroll(self.grid.top, n, true, true),
            (0, b'T') if raw.is_empty() || a != 0 && !raw.contains(';') => {
                self.scroll(self.grid.top, n, false, false)
            }
            (0, b'b') => {
                if let Some(ch) = self.last {
                    for _ in 0..n.min(4096) {
                        self.print(ch)
                    }
                }
            }
            (0, b'r') => {
                let end = if second == 0 { h } else { second.min(h) };
                if n < end {
                    self.grid.top = n - 1;
                    self.grid.bottom = end - 1;
                    self.grid.cup(0, 0);
                }
            }
            (0, b's') if raw.is_empty() => self.grid.save(),
            (0, b'u') if raw.is_empty() => self.grid.restore(),
            (0, b'q') if s.ends_with(' ') => {
                self.shape = if (1..=6).contains(&a) { a as u8 } else { 1 }
            }
            (0, b'p') if s == "!" => {
                // DECSTR leaves the keyboard stack, mouse, paste, focus
                // reporting, rendition hints and alternate screen in place.
                self.modes.hidden = false;
                self.modes.app_cursor = false;
                self.modes.app_keypad = false;
                self.modes.insert = false;
                self.grid.top = 0;
                self.grid.bottom = h - 1;
                self.link = None;
                self.grid.cursor = Cursor {
                    x,
                    y,
                    ..Default::default()
                };
                self.grid.saved = Cursor::default();
                self.grid.saved_wrap = self.grid.pending;
            }
            _ => {}
        }
    }
}
