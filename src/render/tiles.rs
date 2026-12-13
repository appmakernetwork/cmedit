//! Per-tile image lifetime. Kitty can retain an upload across a menu
//! occlusion. Sixel shares the cell surface and redraws damaged pictures.
use crate::{
    caps::Protocol,
    dialog::Rect,
    editor::Editor,
    folder::{
        Kind,
        git::{Badge, State},
        icon,
    },
    formats::image::Image,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Tile {
    pub(super) rect: Rect,
    image: u32,
    slot: usize,
    index: usize,
    kind: Kind,
    label: bool,
    badge: Option<Badge>,
    theme: super::theme::Theme,
    key: (u64, u64),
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
#[derive(PartialEq, Eq)]
struct UploadKey((u64, u64), usize, usize, super::theme::Theme);
pub(super) fn label_rect(e: &Editor, rect: Rect) -> Option<Rect> {
    let (_, cw, ch) = e.caps.pixels()?;
    let l = e.layout();
    if !e.config.folder_font
        || rect.h < 3
        || rect.w < 4
        || cw > 48
        || ch > 64
        || rect.w * cw > 1024
        || rect.y + rect.h > l.top + l.view.height
        || rect.x + rect.w > l.cols
    {
        return None;
    }
    Some(Rect {
        x: rect.x,
        y: rect.y + rect.h - 2,
        w: rect.w - 1,
        h: 2,
    })
}
impl Tile {
    fn label_image(self, name: &str, cw: usize, ch: usize) -> Image {
        use super::Style;
        use crate::picture::{Point, font::Font, paint::Canvas};
        let (w, h) = (self.rect.w * cw, self.rect.h * ch);
        let mut image = super::strips::empty(w, h);
        let style = if self.selected {
            Style::Focus
        } else if matches!(self.kind, Kind::Directory | Kind::Parent) {
            Style::Type
        } else {
            Style::Text
        };
        let (fg, bg) = self.theme.rgb(style);
        image.pixels.fill([bg[0], bg[1], bg[2], 255]);
        let font = Font::face(false, false);
        let size = (ch as f32 * 0.8).clamp(7., 36.);
        let color = [fg[0], fg[1], fg[2], 255];
        let mut canvas = Canvas::new(&mut image);
        let mut text = name
            .chars()
            .filter(|c| !c.is_control())
            .take(512)
            .peekable();
        for j in 0..2 {
            let mut ink = vec![];
            let mut advance = 0.;
            let mut prev = None;
            while let Some(&c) = text.peek() {
                let (kern, width) = font.advance(prev, c, size, true);
                if !ink.is_empty() && advance + kern + width + 4. > w as f32 {
                    break;
                }
                text.next();
                ink.push((advance + kern, c));
                advance += width + kern;
                prev = Some(c);
            }
            if j == 1 && text.peek().is_some() {
                let dots = font.advance(None, '…', size, false).1;
                while let Some((x, _)) = ink.pop() {
                    if x + dots <= w as f32 {
                        ink.push((x, '…'));
                        advance = x + dots;
                        break;
                    }
                }
            }
            let left = (w as f32 - advance) * 0.5;
            for (x, c) in ink {
                font.glyph(
                    &mut canvas,
                    Point::new(left + x, (j * ch) as f32 + ch as f32 * 0.78),
                    c,
                    size,
                    false,
                    color,
                );
            }
            if text.peek().is_none() {
                break;
            }
        }
        if self.cut {
            for p in &mut image.pixels {
                for c in 0..3 {
                    p[c] = ((p[c] as u16 + bg[c] as u16) / 2) as u8;
                }
            }
        }
        image
    }

    pub(super) fn native(self, e: &Editor) -> Image {
        let folder = e.doc().folder.as_ref().unwrap();
        if self.label {
            return self.label_image(
                &folder.entries[self.index].name,
                crate::platform::gui::CELL.0,
                crate::platform::gui::CELL.1,
            );
        }
        let generated;
        let img = if !folder.details
            && let Some(img) = folder.entries[self.index].thumb.as_deref()
        {
            img
        } else {
            generated = icon(self.kind);
            &generated
        };
        let (w, h) = crate::platform::gui::CELL;
        let (w, h) = (w * self.rect.w, h * self.rect.h);
        let mut dest = super::strips::empty(w, h);
        for y in 0..h {
            for x in 0..w {
                let mut p = img.pixels[(y * img.height / h) * img.width + x * img.width / w];
                if self.cut {
                    p[3] /= 2;
                }
                dest.pixels[y * w + x] = p;
            }
        }
        if let Some(b) = self.badge {
            stamp(&mut dest, b, self.theme)
        }
        dest
    }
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
                            && a.kind == b.kind
                            && a.index == b.index;
                    a.rect != b.rect
                        || a.visible != b.visible
                        || a.key != b.key
                        || a.image != b.image && !covered
                }))
    }
    pub fn plan(&self, e: &Editor) -> Vec<Tile> {
        let mut v = vec![];
        let Some(f) = e.doc().folder.as_ref() else {
            return v;
        };
        let Some((protocol, cw, ch)) = e.caps.pixels() else {
            return v;
        };
        if f.look.is_some()
            || e.rows < 8
            || e.cols < 18
            || e.panel.visible
            || e.loading.is_some()
            || e.terminal.activity.is_some()
            || e.explorer.modal.is_some()
            || e.settings.is_some()
            || e.picker.is_some()
        {
            return v;
        }
        let l = e.layout();
        let g = f.grid(l, Some((cw, ch)));
        let menu = e
            .menu
            .as_ref()
            .filter(|m| m.open && super::folder_menu::plan(e).is_none())
            .map(|m| m.rect(e.rows, e.cols).0);
        let dialog = e.dialog.as_ref().map(|d| d.rect(e.rows, e.cols));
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
                (3_000_000_000 + entry.kind as u32, (0, 0))
            };
            let cut = ignored
                || e.explorer.clip.as_ref().is_some_and(|(_, cut)| *cut)
                    && e.explorer.files.contains(&entry.path);
            let image =
                image + badge.map_or(0, Badge::id) * 1_000_000 + if cut { 100_000 } else { 0 };
            let tile = Tile {
                label: false,
                badge,
                theme: super::theme::Theme::resolve(&e.config.theme, e.light_background),
                cut,
                rect: r,
                image,
                slot: i + 1,
                index: i,
                kind: entry.kind,
                key,
                protocol,
                selected: i == f.selected
                    || f.marks.contains(&i)
                    || f.drag.is_some_and(|(_, target, _)| target == Some(i)),
                visible: !f.location.as_ref().is_some_and(|p| r.y < 2 + p.rows(l))
                    && !menu.is_some_and(|m| overlaps(m, r))
                    && !dialog.is_some_and(|d| overlaps(d, r)),
            };
            v.push(tile);
            if (f.naming.is_none() || i != f.selected)
                && let Some(r) = label_rect(e, tile_rect)
            {
                let id =
                    3_100_000_000 + i as u32 * 4 + u32::from(tile.selected) + 2 * u32::from(cut);
                v.push(Tile {
                    label: true,
                    badge: None,
                    rect: r,
                    slot: 100_000 + i + 1,
                    image: id,
                    key: (e.doc().id, f.revision),
                    visible: !f.location.as_ref().is_some_and(|p| r.y < 2 + p.rows(l))
                        && !menu.is_some_and(|m| overlaps(m, r))
                        && !dialog.is_some_and(|d| overlaps(d, r)),
                    ..tile
                });
            }
        }
        v
    }
    pub fn draw(&mut self, e: &Editor, pictures: Vec<Tile>, out: &mut String, full: bool) {
        let needed: BTreeSet<_> = pictures
            .iter()
            .filter(|t| t.protocol == Protocol::Kitty)
            .map(|t| t.image)
            .collect();
        for old in &self.last {
            if old.protocol == Protocol::Kitty && old.visible && !pictures.contains(old) {
                let _ = write!(
                    out,
                    "\x1b_Ga=d,d=i,q=2,i={},p={}\x1b\\",
                    old.image, old.slot
                );
            }
        }
        self.uploaded.retain(|id, _| {
            if needed.contains(id) {
                true
            } else {
                let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={id}\x1b\\");
                false
            }
        });
        let (cw, ch) = e.caps.cell_size().unwrap_or((8, 16));
        for t in &pictures {
            if !t.visible || !full && self.last.contains(t) {
                continue;
            }
            let Some(f) = e.doc().folder.as_ref() else {
                break;
            };
            let r = t.rect;
            let id = t.image;
            let generated;
            let img = if t.label {
                generated = t.label_image(&f.entries[t.index].name, cw, ch);
                &generated
            } else if !f.details
                && let Some(img) = f.entries[t.index].thumb.as_deref()
            {
                img
            } else {
                generated = icon(t.kind);
                &generated
            };
            let mut decorated;
            let img = if (t.cut || t.badge.is_some()) && !t.label {
                decorated = img.clone();
                if let Some(badge) = t.badge {
                    stamp(&mut decorated, badge, t.theme)
                }
                if t.cut {
                    for p in &mut decorated.pixels {
                        p[3] /= 2
                    }
                }
                &decorated
            } else {
                img
            };
            out.push_str("\x1b7");
            let key = UploadKey(t.key, img.width, img.height, t.theme);
            if t.protocol == Protocol::Kitty && self.uploaded.get(&id) != Some(&key) {
                upload(out, id, img);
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
                Protocol::Sixel => super::graphics::Placement::tile(img, r, cw, ch, out),
            }
            out.push_str("\x1b8")
        }
        self.last = pictures
    }
}
pub(super) fn upload(out: &mut String, id: u32, img: &Image) {
    upload_rgba(out, id, img.width, img.height, img.pixels.as_flattened());
}

pub(super) fn upload_rgba(out: &mut String, id: u32, width: usize, height: usize, pixels: &[u8]) {
    let _ = write!(out, "\x1b_Ga=t,f=32,q=2,i={id},s={width},v={height},");
    let mut chunks = pixels.chunks(3072).peekable();
    while let Some(bytes) = chunks.next() {
        out.push_str(if chunks.peek().is_some() {
            "m=1;"
        } else {
            "m=0;"
        });
        crate::encoding::base64(bytes, out);
        out.push_str("\x1b\\");
        if chunks.peek().is_some() {
            out.push_str("\x1b_G")
        }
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
fn stamp(img: &mut Image, b: Badge, theme: super::theme::Theme) {
    use crate::picture::{Point, font::Font, paint::Canvas};
    let n = img.width.min(img.height);
    if n < 16 || b.state == State::Ignored {
        return;
    }
    let radius = (n / 5).clamp(7, 40);
    let (x, y) = (img.width - radius - 1, img.height - radius - 1);
    let (fg, bg) = theme.rgb(badge_style(b));
    for row in y - radius..=y + radius {
        for col in x - radius..=x + radius {
            let d = (col.abs_diff(x)).pow(2) + (row.abs_diff(y)).pow(2);
            if d <= radius * radius {
                let color = if d > (radius - 2).pow(2) || b.inside && d < (radius / 3).pow(2) {
                    bg
                } else {
                    fg
                };
                img.pixels[row * img.width + col] = [color[0], color[1], color[2], 255]
            }
        }
    }
    if !b.inside {
        let font = Font::face(false, false);
        let size = radius as f32 * 1.45;
        let c = b.letter();
        let x = x as f32 - font.advance(None, c, size, false).1 * 0.5;
        let point = Point::new(x, y as f32 + size * 0.36);
        font.glyph(
            &mut Canvas::new(img),
            point,
            c,
            size,
            false,
            [bg[0], bg[1], bg[2], 255],
        );
    }
}
