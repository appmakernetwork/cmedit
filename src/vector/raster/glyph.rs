//! A bounded cache of alpha coverage. Layout positions keep their full
//! precision. Only a raster stamp uses quarter-pixel phases. The caller
//! applies color, opacity and blend mode when compositing the stamp.
#[cfg(test)]
use super::blank;
use super::{
    Blend, Brush, Budget, Image, Ink, Kind, Matrix, Node, Pixel, Rect, Rule, Scan, try_blank,
};
use crate::vector::{Path, font::hint::Size};
use std::{collections::HashMap, sync::Arc};
const LIMIT: usize = 8 * 1024 * 1024;
const PIXELS: usize = 16 * 1024;
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct Key {
    face: usize,
    id: usize,
    linear: [i32; 4],
    x: u8,
    y: u8,
}
struct Mask {
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    alpha: Vec<u8>,
}
type Sizes = HashMap<(usize, i32, i32), Option<Size>>;
pub(super) struct Cache {
    sizes: Sizes,
    masks: HashMap<Key, Mask>,
    bytes: usize,
    steps: usize,
}
impl Default for Cache {
    fn default() -> Self {
        Self {
            sizes: HashMap::new(),
            masks: HashMap::new(),
            bytes: 0,
            steps: 24_000_000,
        }
    }
}
impl Cache {
    pub fn draw(
        &mut self,
        node: &Node,
        m: Matrix,
        img: &mut Image,
        scan: &mut Scan,
        budget: &mut Budget<'_>,
    ) -> Option<bool> {
        let hint = node.glyph.as_ref()?;
        let Kind::Fill(path, Brush::Solid(ink), Rule::Nonzero) = &node.op else {
            return None;
        };
        if m.4.abs() > 1e8 || m.5.abs() > 1e8 || m.max_scale() > 384. {
            return None;
        }
        let id = Arc::as_ptr(&hint.face) as usize;
        let linear = [m.0, m.1, m.2, m.3].map(|v| (v * 65536.).round_ties_even() as i32);
        let size_key = (id, linear[0].abs(), linear[3].abs());
        let upright = m.1.abs() < 1e-6
            && m.2.abs() < 1e-6
            && m.0 * m.3 > 0.
            && (2.0..=f32::from(node.hint_ppem.min(96))).contains(&m.3.abs());
        if upright
            && self.sizes.len() < 64
            && !self.sizes.contains_key(&size_key)
            && self.steps > 0
            && self.bytes < LIMIT
        {
            let hinting = Size::new(&hint.face, m.0.abs() as f64, m.3.abs() as f64);
            self.bytes += hinting.as_ref().map_or(0, Size::cost);
            self.sizes.insert(size_key, hinting);
        }
        let size = if upright {
            self.sizes.get(&size_key).and_then(Option::as_ref)
        } else {
            None
        };
        let phase = |n: f32| {
            let q = (n * 4.).round_ties_even() as i32;
            (q.div_euclid(4), q.rem_euclid(4) as u8)
        };
        let (x, px) = phase(m.4);
        let (y, py) = if size.is_some() {
            (m.5.round_ties_even() as i32, 4)
        } else {
            phase(m.5)
        };
        let key = Key {
            face: id,
            id: hint.id,
            linear,
            x: px,
            y: py,
        };
        if !self.masks.contains_key(&key) {
            if self.bytes >= LIMIT || self.masks.len() >= 16384 {
                return None;
            }
            let local = Matrix(m.0, m.1, m.2, m.3, px as f32 * 0.25, (py & 3) as f32 * 0.25);
            let adjusted = size.and_then(|s| s.path_checked(&hint.face, hint.id, &mut self.steps));
            let source = adjusted.as_ref().unwrap_or(path);
            let mask = Mask::raster(scan, source, local, budget)?;
            self.bytes += mask.alpha.len() + size_of::<Key>() + size_of::<Mask>() + 32;
            self.masks.insert(key, mask);
        }
        let mask = self.masks.get(&key)?;
        if !budget.spend(mask.w * mask.h) {
            return Some(false);
        }
        mask.paint(img, x, y, *ink, node);
        Some(true)
    }
}
impl Mask {
    fn raster(scan: &mut Scan, path: &Path, m: Matrix, budget: &mut Budget<'_>) -> Option<Self> {
        let r = path.bounds()?.map(m);
        let Rect { x, y, w, h } = Rect::new(
            r.x.floor(),
            r.y.floor(),
            r.right().ceil() - r.x.floor(),
            r.bottom().ceil() - r.y.floor(),
        );
        if x.abs() > 1e8
            || y.abs() > 1e8
            || w < 1.
            || h < 1.
            || w * h > PIXELS as f32
            || !budget.spend((w * h) as usize)
        {
            return None;
        }
        let t = Matrix::translate(-x, -y) * m;
        let (w, h) = (w as usize, h as usize);
        let contours = path.contours(0.035 / m.max_scale().max(0.0001))?;
        scan.edges.clear();
        for contour in contours {
            if let Some(last) = contour.points.last() {
                let mut a = t.map(*last);
                for pt in contour.points {
                    let b = t.map(pt);
                    scan.edge(a, b, h);
                    a = b
                }
            }
        }
        let mut stamp = try_blank(w, h, [0; 4]).ok()?;
        if !scan.draw(
            &mut super::Rows::all(&mut stamp),
            Ink::Color([255; 4]),
            Rule::Nonzero,
            1.,
            Blend::Normal,
            budget,
        ) {
            return None;
        }
        Some(Self {
            x: x as i32,
            y: y as i32,
            w,
            h,
            alpha: stamp.pixels.iter().map(|p| p[3]).collect(),
        })
    }
    fn paint(&self, image: &mut Image, x: i32, y: i32, ink: Pixel, node: &Node) {
        let (dx, dy) = (self.x + x, self.y + y);
        let start_x = (-dx).max(0) as usize;
        let start_y = (-dy).max(0) as usize;
        let end_x = (image.width as i32 - dx).max(0).min(self.w as i32) as usize;
        let end_y = (image.height as i32 - dy).max(0).min(self.h as i32) as usize;
        if start_x >= end_x || start_y >= end_y {
            return;
        }
        for j in start_y..end_y {
            let off = (dy + j as i32) as usize * image.width + (dx + start_x as i32) as usize;
            let data = &mut image.pixels[off..off + end_x - start_x];
            for (dst, &a) in data.iter_mut().zip(&self.alpha[j * self.w + start_x..]) {
                if a != 0 {
                    node.blend.over(dst, ink, node.opacity * a as f32 / 255.)
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/original/font_keys.rs"]
pub(super) mod original_keys;
