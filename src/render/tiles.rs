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

pub(super) const FIRST: u32 = 3_000_000_000;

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
    covered: Option<Rect>,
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

pub(super) fn label_width(e: &Editor, file: &Entry) -> Option<f32> {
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
    Some(width)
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
    let width = label_width(e, file)?;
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
    #[cfg(test)]
    pub(super) fn dimmed(self) -> bool {
        self.cut
    }

    pub(super) fn complete(self) -> bool {
        self.covered.is_none()
    }
    pub(super) fn visible(self) -> bool {
        self.covered != Some(self.rect)
    }

    // Keep the complete upload while changing just the placement. Slot
    // numbers below 200000 are reserved for complete icons and labels.
    pub(super) fn pieces(self) -> impl Iterator<Item = (usize, Rect)> {
        fragments(self.rect, self.covered)
            .into_iter()
            .enumerate()
            .filter(|(_, r)| r.w > 0 && r.h > 0)
            .map(move |(i, r)| {
                (
                    if self.covered.is_some() {
                        300_000 + 4 * self.slot + i
                    } else {
                        self.slot
                    },
                    r,
                )
            })
    }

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
        // For Sixel, antialias the ink over the actual background, then
        // leave plain background pixels to the host terminal. Painting
        // them with the nearest colour in the cube creates visible bands.
        if self.protocol == Protocol::Sixel {
            image.pixels.fill([bg[0], bg[1], bg[2], 255]);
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
        if self.protocol == Protocol::Sixel {
            for p in &mut image.pixels {
                if p[..3] == bg {
                    p[3] = 0;
                }
            }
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
            let bg = self
                .theme
                .rgb(if self.selected {
                    if e.explorer.focused {
                        Style::Selected
                    } else {
                        Style::Focus
                    }
                } else {
                    Style::Text
                })
                .1;
            for p in &mut Arc::make_mut(&mut img).pixels {
                if self.protocol == Protocol::Sixel {
                    // Sixel has binary alpha. Dim ink against the actual
                    // cell colour and keep its original silhouette.
                    for k in 0..3 {
                        p[k] = p[k].midpoint(bg[k]);
                    }
                } else {
                    p[3] /= 2;
                }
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
// A cell popup occupies a rectangle of its own. Neither an overlaid
// icon nor the cell-only fallback may paint on top of it. When more than
// one popup covers the same tile use the bounds of their intersections.
pub(super) fn cover(r: Rect, overlays: [Option<Rect>; 3]) -> Option<Rect> {
    overlays
        .into_iter()
        .flatten()
        .filter_map(|o| {
            let x = o.x.max(r.x);
            let y = o.y.max(r.y);
            let w = (o.x + o.w).min(r.x + r.w).saturating_sub(x);
            let h = (o.y + o.h).min(r.y + r.h).saturating_sub(y);
            (w > 0 && h > 0).then_some(Rect { x, y, w, h })
        })
        .reduce(|a, b| {
            let x = a.x.min(b.x);
            let y = a.y.min(b.y);
            Rect {
                x,
                y,
                w: (a.x + a.w).max(b.x + b.w) - x,
                h: (a.y + a.h).max(b.y + b.h) - y,
            }
        })
}
pub(super) fn fragments(r: Rect, covered: Option<Rect>) -> [Rect; 4] {
    let Some(c) = covered else {
        return [r, Rect::default(), Rect::default(), Rect::default()];
    };
    let right = c.x + c.w;
    let bottom = c.y + c.h;
    [
        Rect { h: c.y - r.y, ..r },
        Rect {
            y: bottom,
            h: r.y + r.h - bottom,
            ..r
        },
        Rect {
            x: r.x,
            w: c.x - r.x,
            ..c
        },
        Rect {
            x: right,
            w: r.x + r.w - right,
            ..c
        },
    ]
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
                    // Labels use local damage. Equal-sized badge discs
                    // overwrite one another without clearing the grid.
                    let covered = (a.label && b.label)
                        || a.badge.is_some()
                            && b.badge.is_some()
                            && a.icon == b.icon
                            && a.index == b.index;
                    a.rect != b.rect
                        || a.cell != b.cell
                        || a.protocol != b.protocol
                        || a.covered != b.covered
                        || a.key != b.key
                        || a.image != b.image && !covered
                }))
    }
    pub(super) fn prepare(
        &mut self,
        new: &[Tile],
        screen: &super::Screen,
        previous: &mut super::Screen,
    ) {
        if !self
            .last
            .first()
            .is_some_and(|t| t.protocol == Protocol::Sixel)
        {
            return;
        }
        // A geometry or visibility change already required a full redraw.
        // A cut, focus or selection change may only replace part of the ink.
        for (old, now) in self.last.iter().zip(new) {
            if old.label && old.visible() && old != now {
                previous.damage(old.rect);
            }
        }
        // A background change (e.g. moving focus into the explorer) can
        // erase an unchanged icon. Only reuse pixels that survive emit.
        self.last
            .retain(|t| !t.visible() || !screen.changed(previous, t.rect));
    }
    pub fn plan(e: &Editor, f: &Folder, l: Layout) -> Vec<Tile> {
        let mut v = vec![];
        let Some((protocol, cw, ch)) = e.caps.pixels() else {
            return v;
        };
        if f.look.is_some()
            || (e.caps.windowed() && !e.config.graphics)
            || e.rows < 8
            || e.cols < 18
            || e.panel.visible
            || e.loading.is_some()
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
        let dropdown = menu.filter(|_| e.menu.as_ref().is_some_and(|m| m.bar.is_some()));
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
            // Context menus own their intersecting tiles. A menu-bar
            // dropdown can extend across much of the grid. Preserve the
            // exposed artwork by cropping the existing placements.
            let hidden = dropdown.is_none() && cover(tile_rect, [menu, None, None]).is_some();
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
                (FIRST + 100 + i as u32, (e.doc().id, f.revision))
            } else {
                (FIRST + entry.icon as u32, (0, 0))
            };
            let cut = ignored || e.explorer.is_cut(&entry.path);
            let image =
                image + badge.map_or(0, Badge::id) * 1_000_000 + if cut { 100_000 } else { 0 };
            let selected = i == f.selected
                || f.marks.contains(&i)
                || f.drop_target() == Some(crate::folder::DropTarget::Tile(i));
            let tile = Tile {
                label: false,
                badge,
                theme: super::theme::Theme::resolve(e),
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
                covered: if hidden {
                    Some(r)
                } else {
                    cover(r, [candidates, dropdown, dialog])
                },
            };
            v.push(tile);
            if (f.naming.is_none() || i != f.selected)
                && let Some(r) = label_rect(e, f, entry, tile_rect, (cw, ch))
                && r.y + r.h <= l.top + l.view.height
            {
                // The low bit switches between the selected and unselected
                // label. An inactive selection can have different ink.
                let id = FIRST
                    + 100_000_000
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
                    covered: if hidden {
                        Some(r)
                    } else {
                        cover(r, [candidates, dropdown, dialog])
                    },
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
        // Keep only already uploaded alternates of tiles still in view,
        // never more than 4 MiB of extra terminal-side pixels. A change to
        // the listing, cell geometry or theme invalidates both variants.
        let mut room = 4 * 1024 * 1024;
        if !full {
            for t in pictures.iter().filter(|t| t.protocol == Protocol::Kitty) {
                let key = t.upload_key();
                needed.insert(t.image, key);
                let alternate = if t.label {
                    t.image ^ 2
                } else if t.cut {
                    t.image - 100_000
                } else {
                    t.image + 100_000
                };
                for alt in std::iter::once(alternate).chain(t.label.then_some((t.image ^ 1) & !4)) {
                    let bytes = key.size.0 * key.size.1 * 4;
                    if bytes <= room && self.uploaded.get(&alt) == Some(&key) {
                        needed.insert(alt, key);
                        room -= bytes;
                    }
                }
            }
        }
        for old in &self.last {
            if old.protocol == Protocol::Kitty && old.visible() && !pictures.contains(old) {
                for (slot, _) in old.pieces() {
                    let _ = write!(out, "\x1b_Ga=d,d=i,q=2,i={},p={slot}\x1b\\", old.image);
                }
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
            if !t.visible() || !full && self.last.contains(t) {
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
            let sixel = (t.protocol == Protocol::Sixel).then(|| t.pixels(e, strips));
            for (slot, part) in t.pieces() {
                let _ = write!(out, "\x1b[{};{}H", part.y + 1, part.x + 1);
                let x = (part.x - r.x) * cw;
                let y = (part.y - r.y) * ch;
                let (w, h) = (part.w * cw, part.h * ch);
                if let Some(image) = &sixel {
                    // Thumbnail and label rasters already match the full
                    // tile in pixels. Keep a crop at its original scale.
                    debug_assert_eq!((image.width, image.height), (r.w * cw, r.h * ch));
                    super::graphics::sixel(out, w, h, |i, j| {
                        image.pixels[(y + j) * image.width + x + i]
                    });
                } else {
                    let _ = write!(
                        out,
                        "\x1b_Ga=p,q=2,C=1,i={id},p={slot},c={},r={}",
                        part.w, part.h
                    );
                    if part != r {
                        let _ = write!(out, ",x={x},y={y},w={w},h={h}");
                    }
                    out.push_str("\x1b\\");
                }
            }
            out.push_str("\x1b8")
        }
        self.last = pictures
    }
}
pub(super) fn badge_style(b: Badge) -> super::Style {
    Style::Badge(b.state)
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
    let color = theme.rgb(badge_style(b)).0;
    let badge = cache.badge(mark, color, d);
    for (j, row) in badge.pixels.chunks_exact(d).enumerate() {
        let start = (y + j) * img.width + x;
        for (dst, src) in img.pixels[start..start + d].iter_mut().zip(row) {
            Canvas::over(dst, *src);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_crops_partition_the_exposed_icon_without_gaps_or_overdraw() {
        let tile = Rect {
            x: 2,
            y: 3,
            w: 8,
            h: 5,
        };
        for x in 0..12 {
            for y in 0..10 {
                for (w, h) in [(3, 2), (1, 12), (18, 1), (8, 5), (14, 11)] {
                    let popup = Rect { x, y, w, h };
                    let parts = fragments(tile, cover(tile, [None, Some(popup), None]));
                    for i in 0..12 {
                        for j in 0..10 {
                            let count = parts.iter().filter(|r| r.contains(i, j)).count();
                            assert_eq!(
                                count,
                                usize::from(tile.contains(i, j) && !popup.contains(i, j)),
                                "{popup:?} {i},{j}"
                            );
                        }
                    }
                }
            }
        }
    }
}
