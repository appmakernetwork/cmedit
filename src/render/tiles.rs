//! Per-tile image lifetime. Kitty can retain an upload across a menu
//! occlusion. Sixel shares the cell surface and redraws damaged pictures.
use super::{Style, glyphs::Label, strips::Strips, theme::Theme, transport::Transport};
use crate::{
    caps::Protocol,
    dialog::Rect,
    editor::{Editor, Layout},
    folder::{
        Entry, Folder,
        git::{Badge, State},
    },
    formats::image::Image,
    icons::{self, Cache, Icon},
    picture::{
        self,
        font::{Align, Font},
        paint::Canvas,
    },
    vector::font::text::style,
};
use std::{collections::BTreeMap, fmt::Write, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Tile {
    pub(super) rect: Rect,
    image: u32,
    slot: usize,
    pub(super) index: usize,
    icon: Icon,
    pub(super) label: bool,
    badge: Option<Badge>,
    theme: Theme,
    key: (u64, u64),
    cell: (usize, usize),
    protocol: Protocol,
    selected: bool,
    cut: bool,
    pub(super) visible: bool,
}
#[derive(Default)]
pub(super) struct Tiles {
    last: Vec<Tile>,
    uploaded: BTreeMap<u32, UploadKey>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct UploadKey {
    source: (u64, u64),
    cell: (usize, usize),
    size: (usize, usize),
    theme: Theme,
}

fn label_size(ch: usize) -> f32 {
    (ch as f32 * 0.8).round().clamp(8., 64.)
}

// Leave the complete name in the cell plane if Fine cannot set any part
// of it. The same plan chooses the cell fallback and the pixel placement.
fn label_rect(
    e: &Editor,
    folder: &Folder,
    file: &Entry,
    rect: Rect,
    cell: (usize, usize),
) -> Option<Rect> {
    let (cw, ch) = cell;
    if !e.config.folder_font
        || rect.h < 3
        || rect.w < 4
        || cw > 48
        || ch > 64
        || rect.w * cw > 1024
        || rect.x + rect.w > e.cols
    {
        return None;
    }
    let face = e.faces.face(style(false, file.dir(), false));
    let mut prev = None;
    let mut width = 0.;
    for c in file.name.chars() {
        if c.is_control() {
            return None;
        }
        let id = face.glyph(c)?;
        width += face.advance(id) + prev.map_or(0., |p| face.kern(p, id));
        prev = Some(id);
    }
    let mut two = width * label_size(ch) > ((rect.w - 1) * cw) as f32;
    if file.search_hit
        && let Some(parent) = file
            .path
            .parent()
            .and_then(|p| p.strip_prefix(&folder.dir).ok())
    {
        if !parent
            .to_string_lossy()
            .chars()
            .all(|c| !c.is_control() && face.glyph(c).is_some())
        {
            return None;
        }
        two |= !parent.as_os_str().is_empty();
    }
    Some(Rect {
        x: rect.x,
        y: rect.y + rect.h - 2,
        w: rect.w,
        h: 1 + usize::from(two),
    })
}
impl Tile {
    fn upload_key(self) -> UploadKey {
        UploadKey {
            source: self.key,
            cell: self.cell,
            size: (self.rect.w * self.cell.0, self.rect.h * self.cell.1),
            theme: self.theme,
        }
    }
    fn label_image(self, e: &Editor, folder: &Folder, strips: &mut Strips) -> Image {
        let (cw, ch) = self.cell;
        let (w, h) = (self.rect.w * cw, self.rect.h * ch);
        let mut image = super::strips::empty(w, h);
        let file = &folder.entries[self.index];
        let text = if self.selected {
            if e.explorer.focused {
                Style::Selected
            } else {
                Style::Focus
            }
        } else {
            Style::Text
        };
        let (mut fg, bg) = self.theme.rgb(text);
        // Transparent labels let the host terminal's own background and
        // selection show through. Sixel must overwrite the previous name.
        if self.protocol == Protocol::Sixel {
            image.pixels.fill([bg[0], bg[1], bg[2], 255]);
        }
        if !e.caps.windowed() && !self.theme.paints_background() {
            fg = if self.selected {
                [255; 3]
            } else if self.theme == Theme::Light {
                [32; 3]
            } else {
                [216; 3]
            };
        }
        let font = Font::fine(file.dir());
        let mut bold = file.dir();
        let size = label_size(ch);
        let lines = file.label_lines(&folder.dir, (w - cw) as f32, |prev, c| {
            font.advance(prev, c, size, true)
        });
        for (j, text) in lines.iter().enumerate().take(self.rect.h) {
            if j != 0 && file.search_hit && !self.selected {
                fg = self.theme.rgb(Style::Gutter).0;
                bold = false;
            }
            let mut color = [fg[0], fg[1], fg[2], 255];
            if self.cut {
                for k in 0..3 {
                    color[k] = ((fg[k] as u16 * 55 + bg[k] as u16 * 45) / 100) as u8;
                }
            }
            strips.painter.label(
                &mut image,
                Rect {
                    x: 0,
                    y: j * ch,
                    w,
                    h: ch,
                },
                text,
                Label {
                    size,
                    bold,
                    color,
                    align: Align::Center,
                },
            );
        }
        image
    }

    pub(super) fn pixels(self, e: &Editor, strips: &mut Strips) -> Arc<Image> {
        let f = e.doc().folder.as_ref().unwrap();
        if self.label {
            return Arc::new(self.label_image(e, f, strips));
        }
        let cache = &mut strips.icons;
        let (w, h) = (self.rect.w * self.cell.0, self.rect.h * self.cell.1);
        let mut img = if !f.details
            && let Some(thumb) = &f.entries[self.index].thumb
        {
            thumbnail(thumb, w, h)
        } else {
            cache.icon(self.icon, w, h)
        };
        if let Some(b) = self.badge {
            stamp(Arc::make_mut(&mut img), b, self.theme, cache);
        }
        if self.cut {
            for p in &mut Arc::make_mut(&mut img).pixels {
                p[3] /= 2;
            }
        }
        img
    }
}

// Preview workers already centre their pixels on a square. Do not stretch
// it to the aspect of the terminal cells when the box is rectangular.
fn thumbnail(src: &Arc<Image>, w: usize, h: usize) -> Arc<Image> {
    if (src.width, src.height) == (w, h) {
        return src.clone();
    }
    let side = w.min(h);
    let img = picture::scale(src, side, side, &|| false).expect("bounded thumbnail");
    if w == h {
        return Arc::new(img);
    }
    let mut dest = super::strips::empty(w, h);
    for (y, row) in img.pixels.chunks_exact(side).enumerate() {
        let start = (y + (h - side) / 2) * w + (w - side) / 2;
        dest.pixels[start..start + side].copy_from_slice(row);
    }
    Arc::new(dest)
}
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}
impl Tiles {
    pub fn is_empty(&self) -> bool {
        self.last.is_empty() && self.uploaded.is_empty()
    }
    pub fn kitty(&self) -> bool {
        !self.uploaded.is_empty()
    }
    pub fn clear_required(&self, new: &[Tile]) -> bool {
        self.last
            .first()
            .is_some_and(|t| t.protocol == Protocol::Sixel)
            && (new.len() != self.last.len()
                || new.iter().zip(&self.last).any(|(a, b)| {
                    // Opaque labels and equal-size badge discs fully
                    // overwrite their predecessors on a transparent sixel.
                    let covered = (a.label && b.label)
                        || a.badge.is_some()
                            && b.badge.is_some()
                            && a.icon == b.icon
                            && a.index == b.index;
                    a.rect != b.rect
                        || a.cell != b.cell
                        || a.protocol != b.protocol
                        || a.visible != b.visible
                        || a.key != b.key
                        || a.image != b.image && !covered
                }))
    }
    pub fn plan(e: &Editor, f: &Folder, l: Layout) -> Vec<Tile> {
        let mut v = vec![];
        let Some((protocol, cw, ch)) = e.caps.pixels() else {
            return v;
        };
        if f.look.is_some()
            || e.rows < 8
            || e.cols < 18
            || e.panel.visible
            || e.loading.is_some()
            || e.terminal.activity.is_some()
            || !e.graphical_ui()
                && (e.explorer.modal.is_some() || e.settings.is_some() || e.picker.is_some())
        {
            return v;
        }
        let g = f.grid(l, Some((cw, ch)));
        let menu = e
            .menu
            .as_ref()
            .filter(|m| !e.graphical_ui() && m.open && super::folder_menu::plan(e).is_none())
            .map(|m| m.rect(e.rows, e.cols).0);
        let dialog = e
            .dialog
            .as_ref()
            .filter(|_| !e.graphical_ui())
            .map(|d| d.rect(e.rows, e.cols));
        let candidates = f.location.as_ref().and_then(|p| p.popup(l));
        let start = g.cols * f.top;
        for i in start
            ..(start + g.cols * g.rows)
                .min(f.entries.len())
                .min(start + 128)
        {
            let Some(tile_rect) = g.rect(f.top, i) else {
                continue;
            };
            let Some(r) = g.icon(tile_rect) else {
                continue;
            };
            if r.y + r.h > l.top + l.view.height
                || r.x + r.w > e.cols
                || r.w * cw > 512
                || r.h * ch > 512
            {
                continue;
            }
            let entry = &f.entries[i];
            let state = f.git.badge(entry).filter(|_| e.config.folder_git);
            let ignored = state.is_some_and(|b| b.state == State::Ignored);
            let badge = state.filter(|_| !g.details && !ignored);
            let (image, key) = if !g.details && entry.thumb.is_some() {
                (3_000_000_100 + i as u32, (e.doc().id, f.revision))
            } else {
                (3_000_000_000 + entry.icon as u32, (0, 0))
            };
            let cut = ignored
                || e.explorer.clip.as_ref().is_some_and(|(_, cut)| *cut)
                    && e.explorer.files.contains(&entry.path);
            let image =
                image + badge.map_or(0, Badge::id) * 1_000_000 + if cut { 100_000 } else { 0 };
            let selected = i == f.selected
                || f.marks.contains(&i)
                || f.drag.is_some_and(|(_, target, _)| target == Some(i));
            let tile = Tile {
                label: false,
                badge,
                theme: super::theme::Theme::resolve(e.theme_name(), e.light_background),
                cut,
                rect: r,
                image,
                slot: i + 1,
                index: i,
                icon: entry.icon,
                cell: (cw, ch),
                key,
                protocol,
                // Kitty keeps the transparent icon above the selection
                // cells. Only Sixel has to repair the painted-over pixels.
                selected: selected && protocol == Protocol::Sixel,
                visible: !candidates.is_some_and(|p| overlaps(p, r))
                    && !menu.is_some_and(|m| overlaps(m, r))
                    && !dialog.is_some_and(|d| overlaps(d, r)),
            };
            v.push(tile);
            if (f.naming.is_none() || i != f.selected)
                && let Some(r) = label_rect(e, f, entry, tile_rect, (cw, ch))
                && r.y + r.h <= l.top + l.view.height
            {
                // The low bit switches between the selected and unselected
                // label. An inactive selection can have different ink.
                let id = 3_100_000_000
                    + i as u32 * 8
                    + u32::from(selected)
                    + 2 * u32::from(cut)
                    + 4 * u32::from(selected && e.explorer.focused);
                v.push(Tile {
                    label: true,
                    selected,
                    badge: None,
                    rect: r,
                    slot: 100_000 + i + 1,
                    image: id,
                    key: (e.doc().id, f.revision),
                    visible: !candidates.is_some_and(|p| overlaps(p, r))
                        && !menu.is_some_and(|m| overlaps(m, r))
                        && !dialog.is_some_and(|d| overlaps(d, r)),
                    ..tile
                });
            }
        }
        v
    }
    pub fn draw(
        &mut self,
        e: &Editor,
        pictures: Vec<Tile>,
        full: bool,
        strips: &mut Strips,
        tx: &mut Transport,
        out: &mut String,
    ) {
        let mut needed = BTreeMap::new();
        // Keep only already uploaded alternates of labels still in view,
        // never more than 4 MiB of extra terminal-side pixels. A change to
        // the listing, cell geometry or theme invalidates both variants.
        let mut room = 4 * 1024 * 1024;
        if !full {
            for t in pictures.iter().filter(|t| t.protocol == Protocol::Kitty) {
                let key = t.upload_key();
                needed.insert(t.image, key);
                if t.label {
                    let alt = (t.image ^ 1) & !4;
                    let bytes = key.size.0 * key.size.1 * 4;
                    if bytes <= room && self.uploaded.get(&alt) == Some(&key) {
                        needed.insert(alt, key);
                        room -= bytes;
                    }
                }
            }
        }
        for old in &self.last {
            if old.protocol == Protocol::Kitty && old.visible && !pictures.contains(old) {
                let _ = write!(
                    out,
                    "\x1b_Ga=d,d=i,q=2,i={},p={}\x1b\\",
                    old.image, old.slot
                );
            }
        }
        self.uploaded.retain(|id, old| {
            // A full-screen erase may have freed the image. Forget even
            // shared ids, then upload just once per visible variant below.
            if needed.get(id) == Some(old) {
                true
            } else {
                let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={id}\x1b\\");
                false
            }
        });
        for t in &pictures {
            if !t.visible || !full && self.last.contains(t) {
                continue;
            }
            let (cw, ch) = t.cell;
            let r = t.rect;
            let id = t.image;
            out.push_str("\x1b7");
            let key = t.upload_key();
            if t.protocol == Protocol::Kitty && self.uploaded.get(&id) != Some(&key) {
                tx.upload(out, id, &t.pixels(e, strips));
                self.uploaded.insert(id, key);
            }
            let _ = write!(out, "\x1b[{};{}H", r.y + 1, r.x + 1);
            match t.protocol {
                Protocol::Kitty => {
                    let _ = write!(
                        out,
                        "\x1b_Ga=p,q=2,C=1,i={id},p={},c={},r={}\x1b\\",
                        t.slot, r.w, r.h
                    );
                }
                Protocol::Sixel => {
                    super::graphics::Placement::tile(&t.pixels(e, strips), r, cw, ch, out)
                }
            }
            out.push_str("\x1b8")
        }
        self.last = pictures
    }
}
pub(super) fn badge_style(b: Badge) -> super::Style {
    use super::Style;
    match b.state {
        State::Untracked => Style::ActiveNumber,
        State::Staged => Style::String,
        State::Modified => Style::Number,
        State::Conflict => Style::Issue(crate::lint::Severity::Error),
        State::Ignored => Style::Gutter,
    }
}
fn stamp(img: &mut Image, b: Badge, theme: Theme, cache: &mut Cache) {
    let n = img.width.min(img.height);
    if n < 12 || b.state == State::Ignored {
        return;
    }
    let d = (n * 3 / 10).max(12);
    let x = img.width - d - img.width / 32;
    let y = img.height - d - img.height / 32;
    stamp_at(img, b, theme, cache, (x, y), d);
}

pub(super) fn stamp_at(
    img: &mut Image,
    b: Badge,
    theme: Theme,
    cache: &mut Cache,
    (x, y): (usize, usize),
    d: usize,
) {
    let mark = if b.inside {
        icons::Badge::Inside
    } else {
        match b.state {
            State::Untracked => icons::Badge::Untracked,
            State::Staged => icons::Badge::Staged,
            State::Modified => icons::Badge::Modified,
            State::Conflict => icons::Badge::Conflict,
            State::Ignored => return,
        }
    };
    let color = theme
        .rgb(if b.state == State::Conflict {
            Style::Error
        } else {
            badge_style(b)
        })
        .0;
    let badge = cache.badge(mark, color, d);
    for (j, row) in badge.pixels.chunks_exact(d).enumerate() {
        let start = (y + j) * img.width + x;
        for (dst, src) in img.pixels[start..start + d].iter_mut().zip(row) {
            Canvas::over(dst, *src);
        }
    }
}
