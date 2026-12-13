//! Per-tile image lifetime. Kitty can retain an upload across a menu
//! occlusion. Sixel shares the cell surface and redraws damaged pictures.
use crate::{
    caps::Protocol,
    dialog::Rect,
    editor::Editor,
    folder::Kind,
    formats::image::{Image, Mode},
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
    key: (u64, u64),
    protocol: Protocol,
    selected: bool,
    cut: bool,
    pub(super) visible: bool,
}
#[derive(Default)]
pub(super) struct Tiles {
    last: Vec<Tile>,
    uploaded: BTreeMap<u32, (u64, u64)>,
}
impl Tile {
    pub(super) fn native(self, e: &Editor) -> Image {
        let folder = e.doc().folder.as_ref().unwrap();
        let generated;
        let img = if let Some(img) = folder.entries[self.index].thumb.as_deref() {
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
                    a.rect != b.rect
                        || a.visible != b.visible
                        || a.key != b.key
                        || a.image != b.image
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
        if e.rows < 8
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
            .filter(|m| m.open)
            .map(|m| m.rect(e.rows, e.cols).0);
        let dialog = e.dialog.as_ref().map(|d| d.rect(e.rows, e.cols));
        let start = g.cols * f.top;
        for i in start
            ..(start + g.cols * g.rows)
                .min(f.entries.len())
                .min(start + 128)
        {
            let Some(r) = g.rect(f.top, i).and_then(|r| g.icon(r)) else {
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
            let (image, key) = if entry.thumb.is_some() {
                (3_000_000_100 + i as u32, (e.doc().id, f.revision))
            } else {
                (3_000_000_000 + entry.kind as u32, (0, 0))
            };
            let cut = e.explorer.clip.as_ref().is_some_and(|(_, cut)| *cut)
                && e.explorer.files.contains(&entry.path);
            let image = image + if cut { 100_000 } else { 0 };
            v.push(Tile {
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
            })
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
            let img = if let Some(img) = f.entries[t.index].thumb.as_deref() {
                img
            } else {
                generated = icon(t.kind);
                &generated
            };
            let faded;
            let img = if t.cut {
                let mut dim = Image {
                    width: img.width,
                    height: img.height,
                    pixels: img.pixels.clone(),
                    kind: "Cut",
                    mode: Mode::Auto,
                    zoom: 0,
                    x: 0,
                    y: 0,
                };
                for p in &mut dim.pixels {
                    p[3] /= 2
                }
                faded = dim;
                &faded
            } else {
                img
            };
            out.push_str("\x1b7");
            if t.protocol == Protocol::Kitty && self.uploaded.get(&id) != Some(&t.key) {
                upload(out, id, img);
                self.uploaded.insert(id, t.key);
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
    let _ = write!(
        out,
        "\x1b_Ga=t,f=32,q=2,i={id},s={},v={},",
        img.width, img.height
    );
    let mut chunks = img.pixels.as_flattened().chunks(3072).peekable();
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
// Draw small original pictograms at a fixed device size, independent of
// the physical pixel grid and its aspect ratio.
fn icon(kind: Kind) -> Image {
    let mut img = Image {
        pixels: vec![[0; 4]; 4096],
        width: 64,
        height: 64,
        kind: "Icon",
        mode: Mode::Auto,
        x: 0,
        y: 0,
        zoom: 0,
    };
    let accent = match kind {
        Kind::Pdf => [213, 67, 79, 255],
        Kind::Image => [28, 155, 108, 255],
        Kind::Code => [111, 86, 217, 255],
        Kind::Audio | Kind::Video => [199, 85, 180, 255],
        Kind::Archive => [173, 103, 32, 255],
        _ => [53, 125, 213, 255],
    };
    for y in 0i32..64 {
        for x in 0i32..64 {
            let p = &mut img.pixels[(y * 64 + x) as usize];
            if kind == Kind::Directory || kind == Kind::Parent {
                if (5..59).contains(&x)
                    && ((17..52).contains(&y) || (10..17).contains(&y) && x < 17 + y)
                {
                    *p = [211, 141, 42, 255]
                }
                if (4..60).contains(&x) && (22..54).contains(&y) {
                    *p = if y < 26 {
                        [255, 224, 134, 255]
                    } else {
                        [255, 193, 75, 255]
                    }
                }
                if kind == Kind::Parent
                    && ((28..36).contains(&x) && (32..49).contains(&y)
                        || (26..40).contains(&y) && (32 - x).abs() <= y - 26)
                {
                    *p = [116, 70, 14, 255]
                }
            } else if (12..52).contains(&x) && (5..59).contains(&y) && x - y < 33 {
                *p = if x >= 38 && y < 19 {
                    [160, 184, 205, 255]
                } else {
                    [232, 240, 250, 255]
                };
                if (18..46).contains(&x)
                    && ((24..27).contains(&y)
                        || (31..34).contains(&y)
                        || (38..41).contains(&y) && x < 39)
                {
                    *p = accent
                }
                if (46..55).contains(&y) && (16..48).contains(&x) {
                    *p = accent
                }
            }
        }
    }
    img
}
