//! Retouch the image as displayed, preserving independent drawings. The
//! sample surface and the undo record allocate only blocks touched by ink.
use super::{
    Image, Patch, Pixel, Point, Rect, Shape, Stop, Stroke, Tool, check, expand, sample::Offset,
};
use crate::picture::paint::Canvas;
use std::sync::Arc;

const BLOCK: usize = 64;

#[derive(Debug, Clone)]
pub(in crate::picture) struct Block {
    start: usize,
    data: [Pixel; BLOCK],
}

#[derive(Debug, Clone)]
pub(in crate::picture) enum Edits {
    Rectangle(Patch),
    Blocks(Vec<Block>),
}

impl Edits {
    pub(in crate::picture) fn bytes(&self) -> usize {
        match self {
            Self::Rectangle(p) => p.data.len() * size_of::<Pixel>(),
            Self::Blocks(blocks) => blocks.capacity() * size_of::<Block>(),
        }
    }
    /// Swap the very same bytes on apply, undo and redo. The history only
    /// needs the side that isn't currently in the picture.
    pub(in crate::picture) fn swap(&mut self, img: &mut Image) -> Result<(), &'static str> {
        match self {
            Self::Rectangle(p) => {
                // Reject the whole patch before swapping even one row.
                if p.width == 0
                    || p.data.is_empty()
                    || !p.data.len().is_multiple_of(p.width)
                    || p.width > img.width.saturating_sub(p.x)
                    || p.data.len() / p.width > img.height.saturating_sub(p.y)
                    || img.width.checked_mul(img.height) != Some(img.pixels.len())
                {
                    return Err("Retouch patch does not fit this picture");
                }
                for (j, row) in p.data.chunks_exact_mut(p.width).enumerate() {
                    let start = (p.y + j) * img.width + p.x;
                    img.pixels[start..start + p.width].swap_with_slice(row);
                }
            }
            Self::Blocks(blocks) => {
                if blocks.iter().any(|b| b.start >= img.pixels.len()) {
                    return Err("Retouch blocks do not fit this picture");
                }
                for b in blocks {
                    let len = (img.pixels.len() - b.start).min(BLOCK);
                    img.pixels[b.start..b.start + len].swap_with_slice(&mut b.data[..len]);
                }
            }
        }
        Ok(())
    }
}

/// Copy on first paint. Even a one-pixel-wide picture uses at most one
/// index per 64 pixels. A plain photo borrows the base with no index.
pub(super) struct Pixels<'a> {
    base: &'a Image,
    pub(super) width: usize,
    pub(super) height: usize,
    index: Vec<u32>,
    blocks: Vec<Block>,
}

impl<'a> Pixels<'a> {
    pub(super) fn new(base: &'a Image) -> Self {
        Self {
            base,
            width: base.width,
            height: base.height,
            index: vec![],
            blocks: vec![],
        }
    }
    #[inline]
    pub(super) fn get(&self, x: usize, y: usize) -> Pixel {
        let i = y * self.width + x;
        if !self.index.is_empty() {
            let n = self.index[i / BLOCK];
            if n != 0 {
                return self.blocks[n as usize - 1].data[i % BLOCK];
            }
        }
        self.base.pixels[i]
    }

    pub(super) fn row(&self, r: Rect, j: usize, out: &mut Vec<Pixel>) {
        let y = r.y + j;
        if self.index.is_empty() {
            let start = y * self.width + r.x;
            out.extend_from_slice(&self.base.pixels[start..start + r.w]);
        } else {
            out.extend((r.x..r.x + r.w).map(|x| self.get(x, y)));
        }
    }

    fn at_mut(&mut self, x: usize, y: usize) -> &mut Pixel {
        let i = y * self.width + x;
        if self.index.is_empty() {
            self.index.resize(self.base.pixels.len().div_ceil(BLOCK), 0);
        }
        let n = &mut self.index[i / BLOCK];
        if *n == 0 {
            let start = i - i % BLOCK;
            let len = BLOCK.min(self.base.pixels.len() - start);
            let mut block = Block {
                start,
                data: [[0; 4]; BLOCK],
            };
            block.data[..len].copy_from_slice(&self.base.pixels[start..start + len]);
            self.blocks.push(block);
            *n = self.blocks.len() as u32;
        }
        &mut self.blocks[*n as usize - 1].data[i % BLOCK]
    }

    pub(super) fn presented(
        base: &'a Image,
        layers: &[Arc<Shape>],
        dest: Rect,
        src: Option<Rect>,
        stop: Stop<'_>,
    ) -> Result<Self, &'static str> {
        let mut view = Self::new(base);
        for layer in layers {
            view.paint(layer, dest, None, stop)?;
            if let Some(other) = src {
                view.paint(layer, other, Some(dest), stop)?;
            }
        }
        Ok(view)
    }

    fn paint(
        &mut self,
        layer: &Shape,
        clip: Rect,
        exclude: Option<Rect>,
        stop: Stop<'_>,
    ) -> Result<(), &'static str> {
        visit(
            (self.width, self.height),
            layer,
            clip,
            stop,
            |x, y, color| {
                if !exclude.is_some_and(|r| r.contains(x, y)) {
                    Canvas::over(self.at_mut(x, y), color);
                }
            },
        )
    }

    fn finish(mut self, p: Patch) -> Edits {
        for (j, row) in p.data.chunks_exact(p.width).enumerate() {
            for (i, &colour) in row.iter().enumerate() {
                let (x, y) = (p.x + i, p.y + j);
                if self.get(x, y) != colour {
                    *self.at_mut(x, y) = colour
                }
            }
        }
        self.blocks.retain(|b| {
            let len = BLOCK.min(self.base.pixels.len() - b.start);
            self.base.pixels[b.start..b.start + len] != b.data[..len]
        });
        // A dense block list costs more than a contiguous patch and
        // carries no useful sparsity. Compact before storing it in history.
        if self.blocks.len() * size_of::<Block>() >= self.base.pixels.len() * size_of::<Pixel>() {
            let mut data = self.base.pixels.clone();
            for b in self.blocks {
                let n = BLOCK.min(data.len() - b.start);
                data[b.start..b.start + n].copy_from_slice(&b.data[..n]);
            }
            return Edits::Rectangle(Patch {
                x: 0,
                y: 0,
                width: self.width,
                data,
            });
        }
        self.blocks.shrink_to_fit();
        Edits::Blocks(self.blocks)
    }
}

fn full((w, h): (usize, usize)) -> Rect {
    Rect { x: 0, y: 0, w, h }
}

/// Bound the interval between cancellation checks even for filled shapes.
fn visit(
    dims: (usize, usize),
    layer: &Shape,
    rect: Rect,
    stop: Stop<'_>,
    mut f: impl FnMut(usize, usize, Pixel),
) -> Result<(), &'static str> {
    if matches!(layer.tool, Tool::Text | Tool::Number)
        && crate::picture::font::Font::ready(layer.style).is_err()
    {
        return Ok(());
    }
    let rows = (512 * 1024 / rect.w).max(1);
    for y in (rect.y..rect.y + rect.h).step_by(rows) {
        check(stop)?;
        let clip = Rect {
            y,
            h: rows.min(rect.y + rect.h - y),
            ..rect
        };
        Canvas::clipped(dims, clip, &mut f).shape(layer, None)
    }
    Ok(())
}

// Without outlines, use a conservative box near the anchor. The brush
// may still operate elsewhere. Include intersections with lower labels
// when baking other drawings, even if the brush missed the label itself.
fn unavailable_bounds(layer: &Shape, (w, h): (usize, usize)) -> Option<Rect> {
    if !matches!(layer.tool, Tool::Text | Tool::Number)
        || layer.text.is_empty()
        || crate::picture::font::Font::ready(layer.style).is_ok()
    {
        return None;
    }
    let p = layer.a();
    let (l, t, r, b) = if layer.tool == Tool::Number {
        let radius = layer.badge_radius(1.);
        let x = (1.15_f32).max(layer.text.len() as f32 * 0.75) * radius;
        (x, radius * 1.15, x, radius * 1.15)
    } else {
        let size = layer.style.size.max(1.);
        let width = layer
            .text
            .split('\n')
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0);
        let right = (2. * width as f32 + 0.5) * size;
        let left = if layer.style.align == 0 {
            size * 0.5
        } else {
            right
        };
        (
            left,
            size * 0.5,
            right,
            (1.6 * layer.text.split('\n').count() as f32 + 0.5) * size,
        )
    };
    let x = ((p.x - l).floor() as usize).min(w);
    let y = ((p.y - t).floor() as usize).min(h);
    Some(Rect {
        x,
        y,
        w: ((p.x + r).ceil() as usize).min(w).saturating_sub(x),
        h: ((p.y + b).ceil() as usize).min(h).saturating_sub(y),
    })
}

/// Scan top down. A lower layer that overlaps ink we bake must join it,
/// or keeping it as a vector would place it *above* that ink after commit.
/// A one-bit map records actual painted pixels, including glyphs and
/// antialiasing. Empty space inside an outline doesn't count as an overlap.
pub(super) fn baked(
    dims: (usize, usize),
    layers: &[Arc<Shape>],
    write: Rect,
    stop: Stop<'_>,
) -> Result<Vec<usize>, &'static str> {
    let (w, h) = dims;
    let mut selected = vec![];
    let mut ink = Vec::<u64>::new();
    let mut clip = write;
    for (i, layer) in layers.iter().enumerate().rev() {
        if let Some(r) = unavailable_bounds(layer, dims) {
            let left = clip.x.max(r.x);
            let right = (clip.x + clip.w).min(r.x + r.w);
            let top = clip.y.max(r.y);
            let bottom = (clip.y + clip.h).min(r.y + r.h);
            if left < right {
                for y in top..bottom {
                    check(stop)?;
                    if (left..right).any(|x| {
                        let index = y * w + x;
                        write.contains(x, y)
                            || (!ink.is_empty() && ink[index / 64] & (1 << (index % 64)) != 0)
                    }) {
                        return Err(
                            "The text font is not loaded. Cannot merge this label into the picture",
                        );
                    }
                }
            }
            continue;
        }
        let mut hit = false;
        visit(dims, layer, clip, stop, |x, y, _| {
            let pos = y * w + x;
            hit |=
                write.contains(x, y) || (!ink.is_empty() && ink[pos / 64] & (1 << (pos % 64)) != 0);
        })?;
        if !hit {
            continue;
        }
        selected.push(i);
        if i == 0 {
            break;
        }
        if ink.is_empty() {
            ink.resize((w * h).div_ceil(64), 0);
        }
        let mut right = clip.x + clip.w;
        let mut bottom = clip.y + clip.h;
        visit(dims, layer, full(dims), stop, |x, y, _| {
            let pos = y * w + x;
            ink[pos / 64] |= 1 << (pos % 64);
            clip.x = clip.x.min(x);
            clip.y = clip.y.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        })?;
        clip.w = right - clip.x;
        clip.h = bottom - clip.y;
    }
    selected.reverse();
    Ok(selected)
}

impl Offset {
    pub(super) fn shifted(self, r: Rect, (w, h): (usize, usize)) -> Rect {
        let (dx, dy, extra) = match self {
            Offset::Integer(dx, dy) => (dx as f64, dy as f64, 0.),
            Offset::Fractional(dx, dy) => (dx, dy, 1.),
        };
        let axis = |x: usize, n: usize, d: f64, max: usize| {
            let left = ((x as f64 + d).floor() as usize).min(max - 1);
            let right = ((((x + n - 1) as f64 + d).floor() + extra) as usize).min(max - 1);
            (left, right - left + 1)
        };
        let (x, w) = axis(r.x, r.w, dx, w);
        let (y, h) = axis(r.y, r.h, dy, h);
        Rect { x, y, w, h }
    }
}

pub(in crate::picture) struct Applied {
    pub edits: Edits,
    pub baked: Vec<usize>,
    pub tool: Tool,
    pub offset: Option<Point>,
}

impl Stroke {
    /// Separate source and destination windows avoid painting the entire
    /// rectangle between far-apart points. Include interpolation taps, the
    /// boundary of a heal and the full spot search and refinement radius.
    pub(super) fn reads(&self, r: Rect, dims: (usize, usize)) -> (Rect, Option<Rect>) {
        if self.shape.tool == Tool::Heal && self.offset.is_none() {
            return (
                expand(r, (2 * r.w).max(8) + 6, (2 * r.h).max(8) + 6, dims),
                None,
            );
        }
        let dest = if self.shape.tool == Tool::Heal {
            expand(r, 1, 1, dims)
        } else {
            r
        };
        let src = self
            .offset
            .map(|d| Offset::new(d).shifted(dest, dims))
            .filter(|&s| s != dest);
        (dest, src)
    }
    pub(in crate::picture) fn run(
        &self,
        base: &Image,
        layers: &[Arc<Shape>],
        stop: Stop<'_>,
    ) -> Result<Option<Applied>, &'static str> {
        let Some(r) = self.area(base)? else {
            return Ok(None);
        };
        let dims = (base.width, base.height);
        let (dest, src) = self.reads(r, dims);
        let patch = {
            let view = Pixels::presented(base, layers, dest, src, stop)?;
            self.apply(&view, r, stop)?
        };
        let baked = baked(dims, layers, r, stop)?;
        let edits = if baked.is_empty() {
            Edits::Rectangle(patch)
        } else {
            let mut merged = Pixels::new(base);
            for &i in &baked {
                merged.paint(&layers[i], full(dims), None, stop)?;
            }
            merged.finish(patch)
        };
        Ok(Some(Applied {
            edits,
            baked,
            tool: self.shape.tool,
            offset: self.offset,
        }))
    }
}

impl super::Picture {
    pub(crate) fn presented_pixel(&self, img: &Image, p: Point) -> Pixel {
        let x = (p.x as usize).min(img.width - 1);
        let y = (p.y as usize).min(img.height - 1);
        let mut pixel = img.pixels[y * img.width + x];
        let mut paint = |_, _, ink| Canvas::over(&mut pixel, ink);
        let mut canvas = Canvas::clipped(
            (img.width, img.height),
            Rect { x, y, w: 1, h: 1 },
            &mut paint,
        );
        for layer in &self.layers {
            canvas.shape(layer, None);
        }
        pixel
    }
}
