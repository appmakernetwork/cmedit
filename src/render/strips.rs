//! Optional Kitty text rendering. The cell frame always remains available
//! underneath. Cache exact rows in the terminal and bounded glyph masks
//! locally. A placement can move or be clipped without resending pixels.
mod chrome;
use super::{Cell, Screen, Style, theme::Theme, transport::Transport};
use crate::vector::font::text::{TextFaces, style};
use crate::{
    editor::{
        Editor,
        scroll::{Axis, Bar},
    },
    formats::image::{Image, Mode},
    picture::{
        font::{CellMetrics, Font},
        paint::Canvas,
    },
};
use std::{collections::HashMap, fmt::Write};

pub(super) const IDS: u32 = 9_999_999;
const MAX_BYTES: usize = 24 * 1024 * 1024;
const MAX_ROWS: usize = 256;
const MAX_MASKS: usize = 256;

/// Draw one continuous anti-aliased wave in row coordinates. The phase
/// does not restart at a diagnostic boundary, syntax change or selection.
pub(super) fn undercurl(
    dst: &mut Image,
    span: std::ops::Range<usize>,
    pitch: usize,
    y: usize,
    stroke: usize,
    [r, g, b]: [u8; 3],
) {
    let omega = std::f64::consts::TAU / (pitch as f64 * 0.75).max(6.);
    let amplitude = (dst.height as f64 * 0.075).clamp(1., 2.);
    let radius = (stroke as f64 * 0.55).max(0.55) + 0.5;
    let base = y.min(dst.height.saturating_sub(2)) as f64;
    for x in span.start..span.end.min(dst.width) {
        let cy = base + amplitude * (omega * x as f64).sin();
        let lo = (cy - radius).ceil() as usize;
        let hi = (cy + radius).floor() as usize;
        for row in lo..(hi + 1).min(dst.height) {
            let coverage = (radius - (row as f64 - cy).abs()).clamp(0., 1.);
            let alpha = (coverage * 255.).round_ties_even() as u8;
            Canvas::over(&mut dst.pixels[row * dst.width + x], [r, g, b, alpha]);
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Text,
    Grid,
    Bar,
    Footer,
    Title,
    Scrollbar {
        axis: Axis,
        start: usize,
        len: usize,
    },
    Dropdown(usize),
    Menu,
}
impl Role {
    pub(super) fn scrollbar(e: &Editor, bar: Bar, cw: usize, ch: usize) -> Self {
        let (start, len) = bar.pixel_thumb(e, cw, ch);
        Self::Scrollbar {
            axis: bar.axis,
            start,
            len,
        }
    }
    pub(super) fn dropdown(menu: &crate::menu::Menu, index: usize, width: usize) -> Self {
        let hint = index
            .checked_sub(1)
            .and_then(|n| menu.items.get(n))
            .map_or(0, |i| i.hint_width(width));
        Self::Dropdown(hint)
    }
    pub(super) fn mono(self) -> bool {
        matches!(self, Self::Text | Self::Grid)
    }
    pub(super) fn first(self) -> u32 {
        match self {
            Self::Text => 2100000000,
            Self::Title | Self::Grid | Self::Bar | Self::Footer | Self::Scrollbar { .. } => {
                2350000000
            }
            Self::Menu | Self::Dropdown(_) => 2390000000,
        }
    }
    fn z(self) -> u8 {
        match self {
            Self::Text => 0,
            Self::Title | Self::Grid | Self::Bar | Self::Footer | Self::Scrollbar { .. } => 1,
            Self::Menu | Self::Dropdown(_) => 2,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Caret {
    pub column: usize,
    pub block: bool,
    pub ink: [u8; 3],
}
impl Caret {
    pub(super) fn at(s: &Screen, column: usize) -> Self {
        Self {
            column,
            block: s.overwrite,
            ink: s.theme.cursor(),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Key {
    pub role: Role,
    pub theme: Theme,
    pub w: usize,
    pub h: usize,
    pub caret: Option<Caret>,
}
#[derive(PartialEq, Eq)]
struct Card {
    key: Key,
    cols: usize,
    cells: Box<[Cell]>,
}
enum Source {
    Card(Card),
    // A row painted with substitutions can return to native text when
    // it is again exactly aligned with the terminal's cell grid.
    Cells(Key, Box<[Cell]>, bool),
    Prose(Box<super::prose::Key>),
}
struct Cached {
    source: Source,
    last: u64,
    id: u32,
}
impl Cached {
    fn bytes(&self) -> usize {
        match &self.source {
            Source::Cells(key, cells, _) => key.w * key.h * cells.len() * 4,
            Source::Prose(key) => key.bytes(),
            Source::Card(c) => c.cells.len() * (4 * c.key.w * c.key.h + size_of::<Cell>()),
        }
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
    source_x: usize,
    z: u8,
}
#[derive(Default)]
pub(super) struct Strips {
    pub(super) icons: crate::icons::Cache,
    rows: Vec<Cached>,
    placed: Vec<Place>,
    seq: u32,
    frame: u64,
    glyphs: HashMap<(char, usize, usize, u8), Vec<u8>>,
    mask_height: usize,
    prepared: HashMap<u8, Font>,
    faces: TextFaces,
    pub(super) missing: bool,
    pub(super) painter: super::glyphs::Painter,
    showing_prose: bool,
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
/// Source row, top and vertical crop shared by the terminal and window.
/// Only the final one or two rows can live outside the fallback grid.
pub(super) fn text_rows(
    e: &Editor,
    s: &Screen,
    l: crate::editor::Layout,
    ch: usize,
    th: usize,
) -> impl Iterator<Item = (usize, usize, usize, usize)> {
    let scroll = e.doc().scroll_px.min(th - 1);
    let bottom = l.terminal_top.saturating_sub(usize::from(l.hbar)) * ch;
    let rows = s.rows;
    (0..l.view.height + s.extra.len() / s.cols).map(move |j| {
        let source = if j < l.view.height {
            l.top + j
        } else {
            rows + j - l.view.height
        };
        let top = l.top * ch + (j * th).saturating_sub(scroll);
        let crop = scroll.saturating_sub(j * th);
        (
            source,
            top,
            crop,
            (th - crop).min(bottom.saturating_sub(top)),
        )
    })
}

impl Strips {
    pub fn active(&self) -> bool {
        !self.rows.is_empty()
    }
    pub(super) fn track_prose(&mut self, prose: bool) {
        if !prose && self.showing_prose {
            self.painter = Default::default();
        }
        self.showing_prose = prose;
    }
    pub(super) fn sync(&mut self, e: &Editor) -> bool {
        if self.faces.version == e.faces.version {
            return false;
        }
        self.faces = e.faces.clone();
        self.prepared.clear();
        self.painter = Default::default();
        self.glyphs.clear();
        self.missing = false;
        true
    }
    fn mask(&mut self, c: char, w: usize, h: usize, preferred: u8) -> &[u8] {
        if self.mask_height != h {
            self.glyphs.clear();
            self.mask_height = h;
        }
        let (id, gid) = self.faces.select(preferred, c);
        let (id, c) = if matches!(c as u32,0x200c|0x200d|0xfe00..=0xfe0f|0xe0100..=0xe01ef) {
            // Joiners and selectors reserve their original editor
            // positions but have no independent ink.
            (preferred, ' ')
        } else if gid == 0 {
            self.missing = true;
            // Keep the original advance, even for a double-width cell.
            // A missing mark must not overwrite a readable base glyph.
            let fallback = if crate::width::combining(c) {
                ' '
            } else {
                '\u{fffd}'
            };
            (if preferred >= 4 { 4 } else { 0 }, fallback)
        } else {
            (id, c)
        };
        if self.glyphs.len() >= MAX_MASKS && !self.glyphs.contains_key(&(c, w, h, id)) {
            self.glyphs.clear();
        }
        self.glyphs.entry((c, w, h, id)).or_insert_with(|| {
            let font = self
                .prepared
                .entry(id)
                .or_insert_with(|| Font::new(self.faces.face(id).clone()));
            let mut img = empty(w, h);
            font.cell(&mut Canvas::new(&mut img), c, id >= 4);
            img.pixels.into_iter().map(|p| p[3]).collect()
        })
    }
    pub(super) fn raster(&mut self, key: Key, row: &[Cell]) -> Image {
        match key.role {
            Role::Scrollbar { axis, start, len } => {
                return chrome::scrollbar(
                    Key {
                        w: key.w * row.len(),
                        ..key
                    },
                    axis,
                    start,
                    len,
                );
            }
            Role::Title => return self.titles(key, row),
            Role::Footer if let Some(image) = self.footer(key, row) => return image,
            Role::Dropdown(hint) if row.len() >= 5 => return self.dropdown(key, row, hint),
            _ => (),
        }
        let (cw, ch) = (key.w, key.h);
        let mut img = empty(cw * row.len(), ch);
        let mut file = None;
        let mut decorations = None;
        let mut covered = 0;
        let horizontal = row
            .iter()
            .any(|c| c.style == Style::Scroll && matches!(c.ch, '─' | '━'));
        for (x, c) in row.iter().enumerate() {
            if x < covered {
                continue;
            }
            if c.ch == '\0' || c.ch == super::CLEAR {
                continue;
            }
            if let Style::Switch { focus, on } = c.style {
                let cells = if on { 6 } else { 7 };
                if x + cells <= row.len() && row[x + cells - 1].ch == '›' {
                    chrome::switch(&mut img, key, x, cells, focus, on);
                    covered = x + cells;
                    continue;
                }
            }
            // Native rows can contain both the explorer and the document.
            // The divider ends Fine labels before the editor's Mono cells.
            if matches!(c.style, Style::Scroll | Style::Border) {
                file = None;
                if chrome::rule(&mut img, key, x, c, horizontal) {
                    continue;
                }
            }
            let wide = row.get(x + 1).is_some_and(|n| n.ch == '\0');
            let w = if wide { 2 * cw } else { cw };
            let (mut fg, mut bg, flags) = key.theme.raster(c.style);
            let caret = key.caret.filter(|v| v.column == x);
            if let Some(cursor) = caret
                && cursor.block
            {
                fg = bg;
                bg = cursor.ink;
            }
            if let Some(kind) = c.icon
                && row.get(x + 1).is_some_and(|n| n.ch == ' ')
            {
                let side = if key.role == Role::Menu {
                    ch.saturating_sub(2).max(1).min(2 * cw - 1)
                } else {
                    ch.saturating_sub(4).max(8).min(2 * cw).min(ch)
                };
                let icon = self.icons.icon(kind, side, side);
                for y in 0..ch {
                    let start = y * img.width + x * cw;
                    img.pixels[start..start + 2 * cw].fill([bg[0], bg[1], bg[2], 255]);
                }
                for (y, src) in icon.pixels.chunks_exact(icon.width).enumerate() {
                    let start = (y + (ch - side) / 2) * img.width + x * cw + (2 * cw - side) / 2;
                    for (dst, &p) in img.pixels[start..start + icon.width].iter_mut().zip(src) {
                        Canvas::over(dst, p);
                    }
                }
                file = Some(matches!(
                    kind,
                    crate::icons::Icon::Folder | crate::icons::Icon::FolderUp
                ));
                covered = self.file_name(&mut img, key, row, x + 2, file == Some(true));
                continue;
            }
            let bold = flags & crate::vt::BOLD != 0;
            let italic = flags & crate::vt::ITALIC != 0;
            let face = style(
                key.role.mono() && file.is_none(),
                bold || file == Some(true),
                italic,
            );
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
            }
            if flags & (crate::vt::UNDERLINE | crate::vt::CURL | crate::vt::STRIKE) != 0 {
                let metrics = decorations.get_or_insert_with(|| {
                    let mono = key.role.mono();
                    let face = self.faces.face(if mono { 8 } else { 0 });
                    CellMetrics::new(face, cw, ch, mono)
                });
                let mut line = |y: usize| {
                    for row in y..(y + metrics.stroke).min(ch) {
                        let i = row * img.width + x * cw;
                        img.pixels[i..i + w].fill([fg[0], fg[1], fg[2], 255]);
                    }
                };
                if flags & crate::vt::STRIKE != 0 {
                    line(metrics.strike);
                }
                if flags & crate::vt::CURL != 0 {
                    let ink = match c.style {
                        Style::Issue(level, _) => key.theme.diagnostic_color(level),
                        Style::Undercurl(color, _) => color,
                        _ => fg,
                    };
                    undercurl(
                        &mut img,
                        x * cw..x * cw + w,
                        cw,
                        metrics.underline,
                        metrics.stroke,
                        ink,
                    );
                } else if flags & crate::vt::UNDERLINE != 0 {
                    line(metrics.underline);
                }
            }
            if let Some(cursor) = caret
                && !cursor.block
            {
                let [r, g, b] = cursor.ink;
                for y in 0..ch {
                    let i = y * img.width + x * cw;
                    img.pixels[i..i + w.min(2)].fill([r, g, b, 255]);
                }
            }
        }
        img
    }
    fn resident(
        &mut self,
        key: Key,
        cells: &[Cell],
        aligned: bool,
        tx: &mut Transport,
        out: &mut String,
    ) -> Option<u32> {
        // Cell-aligned rows can preserve combining clusters using the
        // terminal shaper. At fractional offsets the raster still owns them.
        if aligned && key.role.mono() && cells.iter().any(|c| c.marks.is_some()) {
            return None;
        }
        if let Some(cached) = self
            .rows
            .iter_mut()
            .find(|r| matches!(&r.source,Source::Cells(k,c,_) if *k==key && &**c==cells))
        {
            if aligned && matches!(cached.source, Source::Cells(_, _, true)) {
                return None;
            }
            cached.last = self.frame;
            return Some(cached.id);
        }
        let face = style(key.role.mono(), false, false);
        let missing = key.role.mono()
            && cells.iter().any(|c| {
                c.ch != '\0' && self.faces.select(face, c.ch).1 == 0
                    || c.marks.as_ref().is_some_and(|marks| {
                        marks.chars().any(|m| self.faces.select(face, m).1 == 0)
                    })
            });
        if missing {
            self.missing = true;
            if aligned {
                return None;
            }
        }
        let img = self.raster(key, cells);
        self.seq = (self.seq + 1) % IDS;
        let id = key.role.first() + self.seq;
        tx.upload(out, id, &img);
        self.rows.push(Cached {
            source: Source::Cells(key, cells.into(), missing),
            id,
            last: self.frame,
        });
        Some(id)
    }
    fn prose_id(&mut self, key: super::prose::Key, tx: &mut Transport, out: &mut String) -> u32 {
        if let Some(item) = self
            .rows
            .iter_mut()
            .find(|r| matches!(&r.source,Source::Prose(k) if **k==key))
        {
            item.last = self.frame;
            return item.id;
        }
        let img = self.painter.raster(&self.faces, &key);
        self.seq = (self.seq + 1) % IDS;
        let id = Role::Text.first() + self.seq;
        tx.upload(out, id, &img);
        self.rows.push(Cached {
            source: Source::Prose(Box::new(key)),
            id,
            last: self.frame,
        });
        id
    }
    fn cards(
        &mut self,
        s: &Screen,
        cw: usize,
        ch: usize,
        plan: &mut Vec<Place>,
        tx: &mut Transport,
        out: &mut String,
    ) {
        let (mut x0, mut y0, mut x1, mut y1) = (s.cols, s.rows, 0, 0);
        for (i, c) in s.cells.iter().enumerate() {
            if c.ch == super::CLEAR {
                continue;
            }
            let (x, y) = (i % s.cols, i / s.cols);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let cols = x1 - x0;
        let rows = (1_048_576 / (cols * cw * ch)).max(1);
        for (index, y) in (y0..y1).step_by(rows).enumerate() {
            let n = rows.min(y1 - y);
            let caret = s
                .cursor
                .filter(|&(cy, cx)| (y..y + n).contains(&cy) && (x0..x1).contains(&cx))
                .map(|(cy, cx)| Caret::at(s, (cy - y) * cols + cx - x0));
            let key = Key {
                role: Role::Menu,
                w: cw,
                h: ch,
                theme: s.theme,
                caret,
            };
            let cells = (y..y + n)
                .flat_map(|j| s.cells[j * s.cols + x0..j * s.cols + x1].iter().cloned())
                .collect();
            let card = Card { key, cols, cells };
            let id = if let Some(item) = self
                .rows
                .iter_mut()
                .find(|r| matches!(&r.source,Source::Card(c) if *c==card))
            {
                item.last = self.frame;
                item.id
            } else {
                let mut img = empty(cols * cw, n * ch);
                for (j, row) in card.cells.chunks_exact(cols).enumerate() {
                    let caret = key.caret.filter(|c| c.column / cols == j).map(|c| Caret {
                        column: c.column % cols,
                        ..c
                    });
                    let band = self.raster(Key { caret, ..key }, row);
                    let at = j * band.pixels.len();
                    img.pixels[at..at + band.pixels.len()].copy_from_slice(&band.pixels);
                }
                self.seq = (self.seq + 1) % IDS;
                let id = Role::Menu.first() + self.seq;
                tx.upload(out, id, &img);
                self.rows.push(Cached {
                    source: Source::Card(card),
                    id,
                    last: self.frame,
                });
                id
            };
            plan.push(Place {
                source_x: 0,
                id,
                slot: 200_000 + index as u32,
                x: x0 * cw,
                y: y * ch,
                w: cols * cw,
                h: n * ch,
                crop: 0,
                z: 6,
            });
        }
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
    pub fn render(
        &mut self,
        e: &Editor,
        s: &Screen,
        underlay: &[Cell],
        reset: bool,
        tx: &mut Transport,
        out: &mut String,
    ) {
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
        let prose = e.prose_view();
        let reset = self.sync(e) || reset || self.showing_prose && !e.config.prose;
        self.track_prose(e.config.prose);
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
        let mut caret_covered = false;
        self.frame += 1;
        let draw = e.loading.is_none();
        let modal = e.has_modal();
        // Page marks and the picture palette have their own overlays up
        // to z=10. Put popups above them without retransmitting the image.
        let raised =
            e.editing_picture() || e.doc().pages().is_some() || e.doc().image_drag.is_some();
        let folder_menu = super::folder_menu::plan(e).is_some();
        {
            let mut line = |role: Role,
                            y: usize,
                            x: usize,
                            len: usize,
                            w: usize,
                            h: usize,
                            at_y: usize,
                            crop: usize,
                            visible: usize| {
                if len == 0 || visible == 0 || x + len > s.cols {
                    return;
                }
                let cells = if underlay.is_empty()
                    || y >= s.rows
                    || matches!(role, Role::Title | Role::Dropdown(_))
                {
                    &s.pixel_row(y)[x..x + len]
                } else {
                    &underlay[y * s.cols + x..y * s.cols + x + len]
                };
                let caret = s
                    .cursor
                    .filter(|&(cy, cx)| !modal && cy == y && cx >= x && cx < x + len)
                    .map(|(_, cx)| Caret::at(s, cx - x));
                let key = Key {
                    role,
                    theme: s.theme,
                    w,
                    h,
                    caret,
                };
                // At fractional scroll positions or a different zoom,
                // the cells underneath may belong to another line.
                let aligned = y < s.rows
                    && at_y == y * ch
                    && crop == 0
                    && visible == ch
                    && h == ch
                    && w == cw;
                if let Some(id) = self.resident(key, cells, aligned, tx, out) {
                    caret_covered |= caret.is_some();
                    next.push(Place {
                        source_x: 0,
                        id,
                        slot: if role == Role::Grid {
                            1 + (y * 1024 + x) as u32
                        } else {
                            1 + y as u32
                        },
                        x: x * cw,
                        y: at_y,
                        w: w * len,
                        h: visible,
                        crop,
                        z: if raised && matches!(role, Role::Dropdown(_)) {
                            11
                        } else {
                            role.z()
                        },
                    })
                }
            };
            line(Role::Title, 0, 0, s.cols, cw, ch, 0, 0, ch);
            for y in [s.rows - 2, s.rows - 1] {
                line(Role::Footer, y, 0, s.cols, cw, ch, y * ch, 0, ch)
            }
            if l.terminal_top < s.rows - 2 {
                let y = l.terminal_top;
                line(Role::Bar, y, 0, s.cols, cw, ch, y * ch, 0, ch);
            }
            // Leave the menu bar and progress message visible while the
            // next document loads, without drawing the old body.
            if draw && e.panel.visible {
                for y in 1..l.terminal_top {
                    line(Role::Bar, y, 0, s.content_end(y), cw, ch, y * ch, 0, ch)
                }
            } else if draw {
                let d = e.doc();
                if l.sidebar > 0 {
                    for y in l.top..l.terminal_top {
                        line(Role::Bar, y, 0, l.sidebar, cw, ch, y * ch, 0, ch);
                    }
                }
                if l.top == 2 {
                    line(
                        Role::Bar,
                        1,
                        l.left,
                        s.cols.saturating_sub(l.left),
                        cw,
                        ch,
                        ch,
                        0,
                        ch,
                    );
                }
                if let Some(f) = &d.folder {
                    let preview = super::preview::plan(e);
                    let candidates = f.location.as_ref().and_then(|p| p.popup(l));
                    let grid = f.grid(l, Some((cw, ch)));
                    for y in l.top..l.terminal_top {
                        // Details has a separate 2x1 icon in each row. Quick
                        // Look owns its picture. Never cover either with text.
                        if preview.is_some_and(|p| (p.rect.y..p.rect.y + p.rect.h).contains(&y)) {
                            continue;
                        }
                        let (role, skip) = if y < l.top + 2 || f.details && y < grid.y {
                            (Role::Bar, 0)
                        } else if f.look.is_some() {
                            (Role::Grid, 0)
                        } else if f.details {
                            (Role::Grid, 3)
                        } else if let Some(r) = candidates.filter(|r| r.contains(r.x, y)) {
                            line(Role::Bar, y, r.x, r.w, cw, ch, y * ch, 0, ch);
                            continue;
                        } else {
                            continue;
                        };
                        line(
                            role,
                            y,
                            l.left + skip,
                            l.view.width.saturating_sub(skip),
                            cw,
                            ch,
                            y * ch,
                            0,
                            ch,
                        );
                    }
                } else if !d.showing_vector() && d.image.is_none() {
                    // Page pixel layers own their body, even when an
                    // underlying reader or table is still attached.
                    let grid = d.table.is_some() || d.pager.is_some() || d.reader.is_some();
                    for y in l.top..l.terminal_top {
                        if grid || l.hbar && y + 1 == l.terminal_top {
                            line(
                                Role::Grid,
                                y,
                                l.sidebar,
                                s.content_end(y).saturating_sub(l.sidebar),
                                cw,
                                ch,
                                y * ch,
                                0,
                                ch,
                            );
                        } else if l.vbar && s.vertical.is_none() {
                            line(Role::Grid, y, s.cols - 1, 1, cw, ch, y * ch, 0, ch);
                        }
                    }
                }
            }
            for bar in [s.vertical, s.horizontal].into_iter().flatten() {
                let r = bar.rect;
                line(
                    Role::scrollbar(e, bar, cw, ch),
                    r.y,
                    r.x,
                    r.w,
                    cw,
                    r.h * ch,
                    r.y * ch,
                    0,
                    r.h * ch,
                );
            }
            if draw
                && prose.is_none()
                && let Some((_, _, tw, th)) = e.strip_metrics()
            {
                for (y, at, crop, visible) in text_rows(e, s, l, ch, th) {
                    // Line numbers move with their text row. Prose already
                    // includes its measured gutter within each strip.
                    if l.gutter != 0 {
                        line(
                            Role::Grid,
                            y,
                            l.sidebar,
                            l.gutter,
                            cw,
                            th,
                            at,
                            crop,
                            visible,
                        );
                    }
                    line(
                        Role::Text,
                        y,
                        l.left,
                        l.view.width,
                        tw,
                        th,
                        at,
                        crop,
                        visible,
                    )
                }
            }
            if draw && let Some(m) = e.menu.as_ref().filter(|m| m.open && !folder_menu) {
                let (r, first) = m.rect(s.rows, s.cols);
                for y in r.y..r.y + r.h {
                    line(
                        Role::dropdown(m, first + y - r.y, r.w),
                        y,
                        r.x,
                        r.w,
                        cw,
                        ch,
                        y * ch,
                        0,
                        ch,
                    )
                }
            }
        }
        // The right margin can be a fraction of a terminal cell. Fill it
        // with the text background so no fallback characters show through.
        if draw
            && prose.is_none()
            && let Some((_, _, tw, _)) = e.strip_metrics()
        {
            let used = l.view.width * tw;
            let w = (l.body_width() * cw).saturating_sub(used);
            let h = l.body_height() * ch;
            if w > 0
                && let Some(id) = self.resident(
                    Key {
                        role: Role::Bar,
                        theme: s.theme,
                        w,
                        h,
                        caret: None,
                    },
                    &[Cell::default()],
                    false,
                    tx,
                    out,
                )
            {
                next.push(Place {
                    source_x: 0,
                    id,
                    slot: 300_000,
                    x: l.left * cw + used,
                    y: l.top * ch,
                    w,
                    h,
                    crop: 0,
                    z: Role::Text.z(),
                });
            }
        }
        if draw && let Some(v) = prose {
            for (i, row) in super::prose::plan(e, v, s.theme).into_iter().enumerate() {
                self.missing |= row.missing;
                let w = row.key.metrics.width;
                let id = self.prose_id(row.key, tx, out);
                next.push(Place {
                    source_x: 0,
                    id,
                    slot: i as u32 + 1,
                    x: row.x,
                    y: row.y,
                    w,
                    h: row.visible,
                    crop: row.crop,
                    z: Role::Text.z(),
                });
            }
        }
        if modal || e.loading.is_some() {
            let popup = super::popup_sheet(e, s);
            let fallback = e
                .completion
                .as_ref()
                .filter(|_| draw)
                .and_then(|completion| e.completion_rect(completion))
                .filter(|_| {
                    popup.cells.iter().any(|c| {
                        c.ch != super::CLEAR
                            && c.ch != '\0'
                            && (self.faces.select(0, c.ch).1 == 0 || c.marks.is_some())
                    })
                });
            if let Some(r) = fallback {
                self.missing = true;
                let clip = crate::dialog::Rect {
                    x: r.x * cw,
                    y: r.y * ch,
                    w: r.w * cw,
                    h: r.h * ch,
                };
                // Clip the existing image placements only. The cell popup
                // stays readable and closing it reuses every original upload.
                for p in std::mem::take(&mut next) {
                    let rect = crate::dialog::Rect {
                        x: p.x,
                        y: p.y,
                        w: p.w,
                        h: p.h,
                    };
                    let covered = super::tiles::cover(rect, [Some(clip), None, None]);
                    if covered.is_none() {
                        next.push(p);
                        continue;
                    }
                    for (i, part) in super::tiles::fragments(rect, covered)
                        .into_iter()
                        .enumerate()
                    {
                        if part.w == 0 || part.h == 0 {
                            continue;
                        }
                        next.push(Place {
                            slot: 10_000_000 + 4 * p.slot + i as u32,
                            x: part.x,
                            y: part.y,
                            w: part.w,
                            h: part.h,
                            source_x: p.source_x + part.x - p.x,
                            crop: p.crop + part.y - p.y,
                            ..p
                        });
                    }
                }
            } else {
                let start = next.len();
                self.cards(&popup, cw, ch, &mut next, tx, out);
                caret_covered |= popup.cursor.is_some() && next.len() > start;
                if raised {
                    for p in &mut next[start..] {
                        p.z = 12;
                    }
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
                    "\x1b7\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i={},p={},x={},y={},w={},h={},X={},Y={},z={}\x1b\\\x1b8",
                    p.y / ch + 1,
                    p.x / cw + 1,
                    p.id,
                    p.slot,
                    p.source_x,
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
        if caret_covered {
            // The cell cursor is at the wrong pixel on a zoomed row.
            // A native fallback row still needs its hardware cursor.
            out.push_str("\x1b[?25l");
        }
        out.push_str(END)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint::Severity;

    #[test]
    fn a_raster_diagnostic_keeps_the_background_and_phase_across_cells() {
        let theme = Theme::Midnight;
        let mut fonts = Strips::default();
        for (cw, ch) in [(4, 8), (9, 20), (12, 24), (20, 40)] {
            let mut s = Screen::default();
            s.reset(1, 8);
            let selected = theme.paint(Style::Selected);
            s.fill(0, 0, 8, ' ', Style::Selected);
            s.fill(0, 1, 6, ' ', Style::Issue(Severity::Warning, selected));
            let key = Key {
                role: Role::Text,
                theme,
                w: cw,
                h: ch,
                caret: None,
            };
            let actual = fonts.raster(key, &s.cells);
            let [r, g, b] = theme.rgb(Style::Selected).1;
            let bg = [r, g, b, 255];
            let mut expected = empty(cw * 8, ch);
            expected.pixels.fill(bg);
            let m = CellMetrics::new(fonts.faces.face(4), cw, ch, true);
            undercurl(
                &mut expected,
                cw..7 * cw,
                cw,
                m.underline,
                m.stroke,
                [224, 175, 104],
            );
            assert_eq!(actual.pixels, expected.pixels);
            let ink = actual
                .pixels
                .chunks_exact(actual.width)
                .filter(|line| line.iter().any(|&p| p != bg))
                .count();
            assert!((2..=7).contains(&ink), "{cw}x{ch} height={ink}");
            assert!(actual.pixels.iter().any(|p| p[0] > r && p[0] < 224));
        }
    }
}

#[cfg(test)]
#[path = "../../tests/original/overlay.rs"]
pub(crate) mod original_overlay;
