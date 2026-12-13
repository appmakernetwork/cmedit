//! Optional Kitty text rendering. The cell frame always remains available
//! underneath. Cache exact rows in the terminal and bounded glyph masks
//! locally. A placement can move or be clipped without resending pixels.
use super::{Cell, Screen, Style, theme::Theme, tiles::upload};
use crate::vector::font::text::{TextFaces, style};
use crate::{
    editor::Editor,
    formats::image::{Image, Mode},
    picture::{Point, font::Font, paint::Canvas},
};
use std::{collections::HashMap, fmt::Write};

const MAX_BYTES: usize = 24 * 1024 * 1024;
const MAX_ROWS: usize = 512;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Text,
    Bar,
    Menu,
}
impl Role {
    fn first(self) -> u32 {
        match self {
            Self::Text => 2100000000,
            Self::Bar => 2350000000,
            Self::Menu => 2390000000,
        }
    }
    fn z(self) -> u8 {
        match self {
            Self::Text => 0,
            Self::Bar => 1,
            Self::Menu => 2,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Key {
    pub role: Role,
    pub theme: Theme,
    pub w: usize,
    pub h: usize,
    pub caret: Option<(usize, bool)>,
}
struct Cached {
    key: Key,
    cells: Vec<Cell>,
    last: u64,
    id: u32,
}
impl Cached {
    fn bytes(&self) -> usize {
        self.key.w * self.key.h * self.cells.len() * 4
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Place {
    id: u32,
    slot: u32,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    crop: usize,
    z: u8,
}
#[derive(Default)]
pub(super) struct Strips {
    rows: Vec<Cached>,
    placed: Vec<Place>,
    seq: u32,
    frame: u64,
    glyphs: HashMap<(char, usize, usize, u8), Vec<u8>>,
    prepared: HashMap<u8, Font>,
    faces: TextFaces,
    pub(super) missing: bool,
}
pub(super) fn empty(w: usize, h: usize) -> Image {
    Image {
        x: 0,
        y: 0,
        zoom: 0,
        kind: "Strip",
        mode: Mode::Auto,
        width: w,
        height: h,
        pixels: vec![[0; 4]; w * h],
    }
}
impl Strips {
    pub fn active(&self) -> bool {
        !self.rows.is_empty()
    }
    pub(super) fn sync(&mut self, e: &Editor) -> bool {
        if self.faces.version == e.faces.version {
            return false;
        }
        self.faces = e.faces.clone();
        self.prepared.clear();
        self.glyphs.clear();
        self.missing = false;
        true
    }
    fn mask(&mut self, c: char, w: usize, h: usize, preferred: u8) -> &[u8] {
        let (id, gid) = self.faces.select(preferred, c);
        if gid == 0 {
            self.missing = true;
        }
        if self.glyphs.len() >= 512 && !self.glyphs.contains_key(&(c, w, h, id)) {
            self.glyphs.clear();
        }
        self.glyphs.entry((c, w, h, id)).or_insert_with(|| {
            let font = self
                .prepared
                .entry(id)
                .or_insert_with(|| Font::new(self.faces.face(id).clone()));
            let size = (h as f32 * 0.92).min(w as f32 * 1.7);
            let advance = font.advance(None, c, size, false).1;
            let mut img = empty(w, h);
            font.glyph(
                &mut Canvas::new(&mut img),
                Point::new((w as f32 - advance) * 0.5, 0.5 * h as f32 + 0.32 * size),
                c,
                size,
                false,
                [255; 4],
            );
            img.pixels.into_iter().map(|p| p[3]).collect()
        })
    }
    pub(super) fn raster(&mut self, key: Key, row: &[Cell]) -> Image {
        let (cw, ch) = (key.w, key.h);
        let mut img = empty(cw * row.len(), ch);
        for (x, c) in row.iter().enumerate() {
            if c.ch == '\0' {
                continue;
            }
            let wide = row.get(x + 1).is_some_and(|n| n.ch == '\0');
            let w = if wide { 2 * cw } else { cw };
            let (fg, bg) = key.theme.rgb(c.style);
            let (bold, italic, underline, strike) = match c.style {
                Style::Terminal(p) => (
                    p.flags & crate::vt::BOLD != 0,
                    p.flags & crate::vt::ITALIC != 0,
                    p.flags & crate::vt::UNDERLINE != 0,
                    p.flags & crate::vt::STRIKE != 0,
                ),
                Style::Rich(p) => (p.bold, p.italic, p.underline, p.strike),
                _ => (
                    matches!(
                        c.style,
                        Style::Keyword
                            | Style::Hot
                            | Style::Focus
                            | Style::Notice
                            | Style::Key
                            | Style::ActiveNumber
                    ),
                    false,
                    false,
                    false,
                ),
            };
            let face = style(key.role == Role::Text, bold, italic);
            let alpha = if let Some(marks) = &c.marks {
                let mut data = self.mask(c.ch, w, ch, face).to_vec();
                for extra in marks.chars().take(8) {
                    for (dst, &v) in data.iter_mut().zip(self.mask(extra, w, ch, face)) {
                        *dst = (*dst).max(v);
                    }
                }
                Some(std::borrow::Cow::Owned(data))
            } else if c.ch != ' ' {
                Some(std::borrow::Cow::Borrowed(self.mask(c.ch, w, ch, face)))
            } else {
                None
            };
            for y in 0..ch {
                let i = y * img.width + x * cw;
                let dst = &mut img.pixels[i..i + w];
                if matches!(c.style, Style::Pixels(..)) {
                    let [r, g, b] = if y < ch / 2 { fg } else { bg };
                    dst.fill([r, g, b, 255]);
                } else if let Some(a) = &alpha {
                    for (j, v) in dst.iter_mut().enumerate() {
                        let a = a[y * w + j] as u32;
                        let mix = |k: usize| {
                            ((fg[k] as u32 * a + bg[k] as u32 * (255 - a) + 127) / 255) as u8
                        };
                        *v = [mix(0), mix(1), mix(2), 255]
                    }
                } else {
                    dst.fill([bg[0], bg[1], bg[2], 255])
                }
                if underline && y + 2 == ch || strike && y == ch / 2 {
                    dst.fill([fg[0], fg[1], fg[2], 255]);
                }
                if y + 2 == ch && matches!(c.style, Style::Issue(_)) {
                    dst.fill([236, 80, 72, 255])
                }
                if key.caret.is_some_and(|(at, _)| at == x) {
                    let overwrite = key.caret.unwrap().1;
                    if !overwrite || y + 2 >= ch {
                        dst[..if overwrite { w } else { 2 }].fill([fg[0], fg[1], fg[2], 255])
                    }
                }
            }
        }
        img
    }
    fn resident(&mut self, key: Key, cells: &[Cell], out: &mut String) -> Option<u32> {
        if let Some(cached) = self
            .rows
            .iter_mut()
            .find(|r| r.key == key && r.cells == cells)
        {
            cached.last = self.frame;
            return Some(cached.id);
        }
        let face = style(key.role == Role::Text, false, false);
        if cells.iter().any(|c| {
            c.ch != '\0' && self.faces.select(face, c.ch).1 == 0
                || c.marks
                    .as_ref()
                    .is_some_and(|marks| marks.chars().any(|m| self.faces.select(face, m).1 == 0))
        }) {
            self.missing = true;
            return None;
        }
        let img = self.raster(key, cells);
        self.seq = (self.seq + 1) % 9_999_999;
        let id = key.role.first() + self.seq;
        upload(out, id, &img);
        self.rows.push(Cached {
            key,
            cells: cells.to_owned(),
            id,
            last: self.frame,
        });
        Some(id)
    }
    fn evict(&mut self, out: &mut String) {
        let mut bytes = self.rows.iter().map(Cached::bytes).sum::<usize>();
        while self.rows.len() > MAX_ROWS || bytes > MAX_BYTES {
            let Some((i, old)) = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.last != self.frame)
                .min_by_key(|(_, r)| r.last)
            else {
                break;
            };
            let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={}\x1b\\", old.id);
            bytes -= old.bytes();
            self.rows.swap_remove(i);
        }
    }
    pub fn render(&mut self, e: &Editor, s: &Screen, reset: bool, out: &mut String) {
        if !e.graphics() && !self.active() {
            return;
        }
        const END: &str = "\x1b[?2026l";
        out.truncate(out.len() - END.len());
        if !e.graphics() {
            for r in &self.rows {
                let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={}\x1b\\", r.id);
            }
            *self = Self::default();
            out.push_str(END);
            return;
        }
        let reset = self.sync(e) || reset;
        if reset {
            for r in &self.rows {
                let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={}\x1b\\", r.id);
            }
            self.rows.clear();
            self.placed.clear()
        }
        let (cw, ch) = e.caps.cell_size().unwrap();
        let l = e.layout();
        let mut next = vec![];
        self.frame += 1;
        let draw = !e.panel.visible
            && e.settings.is_none()
            && e.explorer.modal.is_none()
            && e.dialog.is_none()
            && e.picker.is_none()
            && e.completion.is_none()
            && e.loading.is_none()
            && e.terminal.activity.is_none();
        if draw {
            let mut line = |role: Role,
                            y: usize,
                            x: usize,
                            len: usize,
                            w: usize,
                            h: usize,
                            at_y: usize,
                            crop: usize,
                            visible: usize| {
                if len == 0 || visible == 0 || y >= s.rows || x + len > s.cols {
                    return;
                }
                let cells = &s.cells[y * s.cols + x..y * s.cols + x + len];
                let caret = s
                    .cursor
                    .filter(|&(cy, cx)| cy == y && cx >= x && cx < x + len)
                    .map(|(_, cx)| (cx - x, s.overwrite));
                let key = Key {
                    role,
                    theme: s.theme,
                    w,
                    h,
                    caret,
                };
                if let Some(id) = self.resident(key, cells, out) {
                    next.push(Place {
                        id,
                        slot: 1 + y as u32,
                        x: x * cw,
                        y: at_y,
                        w: w * len,
                        h: visible,
                        crop,
                        z: role.z(),
                    })
                }
            };
            for y in [0, s.rows - 2, s.rows - 1] {
                line(Role::Bar, y, 0, s.cols, cw, ch, y * ch, 0, ch)
            }
            if let Some((_, _, tw, th)) = e.strip_metrics() {
                let scroll = e.doc().scroll_px.min(th - 1);
                let bottom = (l.terminal_top - usize::from(l.hbar)) * ch;
                for j in 0..l.view.height {
                    let y = l.top + j;
                    let at = l.top * ch + (j * th).saturating_sub(scroll);
                    let crop = scroll.saturating_sub(j * th);
                    line(
                        Role::Text,
                        y,
                        l.left,
                        l.view.width,
                        tw,
                        th,
                        at,
                        crop,
                        (th - crop).min(bottom.saturating_sub(at)),
                    )
                }
            }
            if let Some(m) = e.menu.as_ref().filter(|m| m.open) {
                let (r, _) = m.rect(s.rows, s.cols);
                for y in r.y..r.y + r.h {
                    line(Role::Menu, y, r.x, r.w, cw, ch, y * ch, 0, ch)
                }
            }
        }
        for old in &self.placed {
            if !next.contains(old) {
                let _ = write!(out, "\x1b_Ga=d,d=i,q=2,i={},p={}\x1b\\", old.id, old.slot);
            }
        }
        for p in &next {
            if reset || !self.placed.contains(p) {
                let _ = write!(
                    out,
                    "\x1b7\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i={},p={},x=0,y={},w={},h={},X={},Y={},z={}\x1b\\\x1b8",
                    p.y / ch + 1,
                    p.x / cw + 1,
                    p.id,
                    p.slot,
                    p.crop,
                    p.w,
                    p.h,
                    p.x % cw,
                    p.y % ch,
                    p.z
                );
            }
        }
        self.placed = next;
        self.evict(out);
        out.push_str(END)
    }
}
