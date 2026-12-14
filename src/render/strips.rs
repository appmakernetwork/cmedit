//! Optional Kitty text rendering. The cell frame always remains available
//! underneath. Cache exact rows in the terminal and bounded glyph masks
//! locally. A placement can move or be clipped without resending pixels.
mod chrome;
use super::{Cell, Screen, Style, theme::Theme, transport::Transport};
use crate::vector::font::text::{TextFaces, style};
use crate::{
    editor::Editor,
    formats::image::{Image, Mode},
    picture::{font::Font, paint::Canvas},
};
use std::{collections::HashMap, fmt::Write};

const MAX_BYTES: usize = 24 * 1024 * 1024;
const MAX_ROWS: usize = 512;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Text,
    Grid,
    Bar,
    Footer,
    Title,
    Scrollbar { top: usize, len: usize },
    Dropdown(usize),
    Menu,
}
impl Role {
    pub(super) fn dropdown(menu: &crate::menu::Menu, index: usize) -> Self {
        let hint = index
            .checked_sub(1)
            .and_then(|n| menu.items.get(n))
            .map_or(0, |i| crate::width::cells(&i.hint));
        Self::Dropdown(hint)
    }
    pub(super) fn mono(self) -> bool {
        matches!(self, Self::Text | Self::Grid)
    }
    fn first(self) -> u32 {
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
pub(super) struct Key {
    pub role: Role,
    pub theme: Theme,
    pub w: usize,
    pub h: usize,
    pub caret: Option<(usize, bool)>,
}
#[derive(PartialEq, Eq)]
struct Card {
    key: Key,
    cols: usize,
    cells: Box<[Cell]>,
}
enum Source {
    Card(Card),
    Cells(Key, Box<[Cell]>),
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
            Source::Cells(key, cells) => key.w * key.h * cells.len() * 4,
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
            let mut img = empty(w, h);
            font.cell(&mut Canvas::new(&mut img), c, id >= 4);
            img.pixels.into_iter().map(|p| p[3]).collect()
        })
    }
    pub(super) fn raster(&mut self, key: Key, row: &[Cell]) -> Image {
        match key.role {
            Role::Scrollbar { top, len } => return chrome::scrollbar(key, top, len),
            Role::Title => return self.titles(key, row),
            Role::Footer if let Some(image) = self.footer(key, row) => return image,
            Role::Dropdown(hint) if row.len() >= 5 => return self.dropdown(key, row, hint),
            _ => (),
        }
        let (cw, ch) = (key.w, key.h);
        let mut img = empty(cw * row.len(), ch);
        let mut file = None;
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
            let (fg, bg) = key.theme.rgb(c.style);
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
    fn resident(
        &mut self,
        key: Key,
        cells: &[Cell],
        tx: &mut Transport,
        out: &mut String,
    ) -> Option<u32> {
        if let Some(cached) = self
            .rows
            .iter_mut()
            .find(|r| matches!(&r.source,Source::Cells(k,c) if *k==key && &**c==cells))
        {
            cached.last = self.frame;
            return Some(cached.id);
        }
        let face = style(key.role.mono(), false, false);
        if key.role.mono()
            && cells.iter().any(|c| {
                c.ch != '\0' && self.faces.select(face, c.ch).1 == 0
                    || c.marks.as_ref().is_some_and(|marks| {
                        marks.chars().any(|m| self.faces.select(face, m).1 == 0)
                    })
            })
        {
            self.missing = true;
            return None;
        }
        let img = self.raster(key, cells);
        self.seq = (self.seq + 1) % 9_999_999;
        let id = key.role.first() + self.seq;
        tx.upload(out, id, &img);
        self.rows.push(Cached {
            source: Source::Cells(key, cells.into()),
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
        self.seq = (self.seq + 1) % 9_999_999;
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
                .map(|(cy, cx)| ((cy - y) * cols + cx - x0, s.overwrite));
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
                    let caret = key
                        .caret
                        .filter(|&(i, _)| i / cols == j)
                        .map(|(i, ow)| (i % cols, ow));
                    let band = self.raster(Key { caret, ..key }, row);
                    let at = j * band.pixels.len();
                    img.pixels[at..at + band.pixels.len()].copy_from_slice(&band.pixels);
                }
                self.seq = (self.seq + 1) % 9_999_999;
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
                    .map(|(_, cx)| (cx - x, s.overwrite));
                let key = Key {
                    role,
                    theme: s.theme,
                    w,
                    h,
                    caret,
                };
                if let Some(id) = self.resident(key, cells, tx, out) {
                    next.push(Place {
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
            if draw && (e.panel.visible || e.terminal.activity.is_some()) {
                for y in 1..l.terminal_top {
                    line(Role::Bar, y, 0, s.cols, cw, ch, y * ch, 0, ch)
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
                    if let Some(bar) = e.folder_bar(l) {
                        let r = bar.rect;
                        line(
                            Role::Scrollbar {
                                top: bar.start * ch,
                                len: bar.len * ch,
                            },
                            r.y,
                            r.x,
                            1,
                            cw,
                            r.h * ch,
                            r.y * ch,
                            0,
                            r.h * ch,
                        );
                    }
                    let preview = super::preview::plan(e);
                    let header = f.location.as_ref().map_or(3, |p| 2 + p.rows(l).max(1));
                    let grid = f.grid(l, Some((cw, ch)));
                    for y in l.top..l.terminal_top {
                        // Details has a separate 2x1 icon in each row. Quick
                        // Look owns its picture. Never cover either with text.
                        if preview.is_some_and(|p| (p.rect.y..p.rect.y + p.rect.h).contains(&y)) {
                            continue;
                        }
                        let (role, skip) = if y < header || f.details && y < grid.y {
                            (Role::Bar, 0)
                        } else if f.look.is_some() {
                            (Role::Grid, 0)
                        } else if f.details {
                            (Role::Grid, 3)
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
                } else if d.showing_vector() || d.image.is_some() {
                    // A PDF or Word document retains its reflow reader
                    // while showing the page. Its empty cell rows would
                    // form an opaque layer over the actual page pixels.
                    if l.vbar && d.pages().is_some() {
                        for y in l.top..l.terminal_top {
                            line(Role::Grid, y, s.cols - 1, 1, cw, ch, y * ch, 0, ch);
                        }
                    }
                } else if d.table.is_some() || d.pager.is_some() || d.reader.is_some() {
                    for y in l.top..l.terminal_top {
                        line(
                            Role::Grid,
                            y,
                            l.sidebar,
                            s.cols.saturating_sub(l.sidebar),
                            cw,
                            ch,
                            y * ch,
                            0,
                            ch,
                        );
                    }
                } else {
                    for y in l.top..l.terminal_top {
                        if l.hbar && y + 1 == l.terminal_top {
                            line(
                                Role::Grid,
                                y,
                                l.sidebar,
                                s.cols.saturating_sub(l.sidebar),
                                cw,
                                ch,
                                y * ch,
                                0,
                                ch,
                            );
                            continue;
                        }
                        if l.vbar {
                            line(Role::Grid, y, s.cols - 1, 1, cw, ch, y * ch, 0, ch);
                        }
                    }
                }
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
                        Role::dropdown(m, first + y - r.y),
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
                    tx,
                    out,
                )
            {
                next.push(Place {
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
        if draw && modal {
            let popup = super::popup_sheet(e, s);
            let start = next.len();
            self.cards(&popup, cw, ch, &mut next, tx, out);
            if raised {
                for p in &mut next[start..] {
                    p.z = 12;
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
