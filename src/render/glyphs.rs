//! Bounded, quarter-pixel glyph masks shared by prose, chrome and file
//! labels. Only the masks depend on size, style and sub-pixel phase.
//! Placement, colour and background can change without rasterising again.
use super::strips::empty;
use crate::{
    dialog::Rect,
    formats::image::Image,
    picture::{
        Point,
        font::{Align, Font},
        paint::Canvas,
    },
    vector::font::text::TextFaces,
};
use std::collections::HashMap;
type Color = [u8; 4];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Slot {
    pub face: u8,
    pub size: u8,
    pub slant: bool,
}
pub(super) struct Mask {
    width: usize,
    left: i32,
    top: i32,
    values: Box<[u8]>,
}
impl Mask {
    fn render(f: &Font, slot: Slot, ch: char, phase: u8) -> Self {
        let size = slot.size as usize;
        let pad = size / 2 + 3;
        let (w, h) = (size * 2 + 6, size * 2 + 6);
        let baseline = size * 4 / 3 + 2;
        let mut image = empty(w, h);
        f.glyph(
            &mut Canvas::new(&mut image),
            Point::new(pad as f32 + phase as f32 * 0.25, baseline as f32),
            ch,
            size as f32,
            slot.slant,
            [255; 4],
        );
        let mut bounds = (w, h, 0, 0);
        for (i, _) in image.pixels.iter().enumerate().filter(|(_, p)| p[3] != 0) {
            let (x, y) = (i % w, i / w);
            bounds = (
                bounds.0.min(x),
                bounds.1.min(y),
                bounds.2.max(x + 1),
                bounds.3.max(y + 1),
            );
        }
        let (x, y, right, bottom) = bounds;
        let width = right.saturating_sub(x).max(1);
        let mut values = Vec::with_capacity(width * bottom.saturating_sub(y));
        for row in y..bottom {
            values.extend(
                image.pixels[row * w + x..row * w + right]
                    .iter()
                    .map(|p| p[3]),
            );
        }
        Self {
            width,
            left: x as i32 - pad as i32,
            top: y as i32 - baseline as i32,
            values: values.into(),
        }
    }
    pub fn draw(&self, out: &mut Image, at: (i32, i32), color: Color, clip: (i32, i32)) {
        let left = at.0 + self.left;
        let x0 = (clip.0 - left).max(0) as usize;
        let x1 = ((clip.1 - left).max(0) as usize).min(self.width);
        if x0 >= x1 {
            return;
        }
        for (row, alpha) in self.values.chunks_exact(self.width).enumerate() {
            let y = at.1 + self.top + row as i32;
            if y < 0 || y >= out.height as i32 {
                continue;
            }
            let start = y as usize * out.width + (left + x0 as i32) as usize;
            for (p, &a) in out.pixels[start..start + x1 - x0]
                .iter_mut()
                .zip(&alpha[x0..x1])
            {
                if a == 0 {
                    continue;
                }
                if a == 255 {
                    *p = color;
                    continue;
                }
                if p[3] != 255 {
                    let mut ink = color;
                    ink[3] = a;
                    Canvas::over(p, ink);
                    continue;
                }
                for i in 0..3 {
                    p[i] = ((u32::from(color[i]) * a as u32
                        + u32::from(p[i]) * (255 - a as u32)
                        + 127)
                        / 255) as u8
                }
            }
        }
    }
}
struct Masks {
    font: Font,
    items: HashMap<(char, u8), Mask>,
    bytes: usize,
}
#[derive(Default)]
pub(super) struct Painter {
    label_size: Option<u8>,
    slots: HashMap<Slot, Masks>,
    bytes: usize,
}
impl Painter {
    #[cfg(test)]
    pub(super) fn counts(&self) -> impl Iterator<Item = (Slot, usize)> + '_ {
        self.slots.iter().map(|(&k, v)| (k, v.items.len()))
    }
    pub fn get(&mut self, faces: &TextFaces, slot: Slot, c: char, phase: u8) -> &Mask {
        if self.bytes >= 8 * 1024 * 1024
            || self.slots.len() >= 16 && !self.slots.contains_key(&slot)
        {
            *self = Self::default();
        }
        let bucket = self.slots.entry(slot).or_insert_with(|| Masks {
            font: Font::new(faces.face(slot.face).clone()),
            items: HashMap::new(),
            bytes: 0,
        });
        if bucket.items.len() >= 256 && !bucket.items.contains_key(&(c, phase)) {
            self.bytes -= bucket.bytes;
            bucket.bytes = 0;
            bucket.items.clear();
        }
        bucket.items.entry((c, phase)).or_insert_with(|| {
            let mask = Mask::render(&bucket.font, slot, c, phase);
            bucket.bytes += mask.values.len();
            self.bytes += mask.values.len();
            mask
        })
    }
}

pub(super) struct Label {
    pub bold: bool,
    pub align: Align,
    pub size: f32,
    pub color: Color,
}

impl Painter {
    /// Use the same four horizontal phases as Cmedit.FineFont. Unusual
    /// sizes fitted to a narrow control use the exact outline directly.
    pub fn label(&mut self, out: &mut Image, area: Rect, text: &str, label: Label) {
        let faces = TextFaces::default();
        let font = Font::fine(label.bold);
        let clip = (area.x as i32, (area.x + area.w).min(out.width) as i32);
        font.positioned(area, text, label.size, label.align, |at, c, size| {
            if c.is_whitespace() {
                return;
            }
            if size.fract() != 0. || !(1.0..=64.).contains(&size) {
                font.glyph(&mut Canvas::new(out), at, c, size, false, label.color);
                return;
            }
            let slot = Slot {
                face: u8::from(label.bold),
                size: size as u8,
                slant: false,
            };
            if self.label_size != Some(slot.size) {
                self.label_size = Some(slot.size);
                self.slots.retain(|key, bucket| {
                    let stale = key.face <= 1 && !key.slant && key.size != slot.size;
                    if stale {
                        self.bytes -= bucket.bytes;
                    }
                    !stale
                });
            }
            let px = (at.x * 4.).round() as i32;
            let mask = self.get(&faces, slot, c, px.rem_euclid(4) as u8);
            mask.draw(out, (px.div_euclid(4), at.y as i32), label.color, clip);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_fine_labels_reuse_masks_without_caching_the_ink_or_background() {
        let mut painter = Painter::default();
        let mut image = empty(180, 44);
        let mut bytes = 0;
        for (y, color) in [(0, [242, 247, 250, 255]), (22, [20, 70, 179, 255])] {
            let area = Rect {
                x: 5,
                y,
                w: 170,
                h: 22,
            };
            let label = Label {
                color,
                size: 17.,
                align: Align::Center,
                bold: true,
            };
            painter.label(&mut image, area, "Wide Window", label);
            if y == 0 {
                bytes = painter.bytes;
                assert!(bytes > 0);
            } else {
                assert_eq!(bytes, painter.bytes);
            }
            let row = &image.pixels[y * 180..(y + 22) * 180];
            assert!(row.iter().any(|p| (1..255).contains(&p[3])));
            assert!(
                row.iter()
                    .filter(|p| p[3] > 0)
                    .all(|p| p[..3] == color[..3])
            );
        }
        let (first, second) = image.pixels.split_at(180 * 22);
        assert!(first.iter().zip(second).all(|(a, b)| a[3] == b[3]));
    }
}
