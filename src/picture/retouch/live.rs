//! A renderer-local, incremental brush preview. Keep only the visible
//! document's stroke, never a reference to an old image or to its drawings.
use super::{
    Image, Mask, Picture, Pixel, Pixels, Point, Rect, Shape, Tool, area,
    sample::{Offset, blend},
};

const SIDE: usize = 32;
type Tile = [[u8; 5]; SIDE * SIDE];

struct Brush<'a> {
    shape: &'a Shape,
    size: usize,
    offset: Option<Point>,
    id: u64,
}

impl Picture {
    fn preview_brush(&self) -> Option<Brush<'_>> {
        if !self.editing {
            return None;
        }
        let brush = if let Some(s) = &self.draft {
            Brush {
                shape: s,
                size: self.brush,
                offset: self.retouch_offset(s.a()),
                id: self.stroke_id,
            }
        } else {
            // The most recent release stays visible until the worker lands.
            let stroke = self.strokes.back().or(self.painting.as_deref())?;
            Brush {
                shape: &stroke.shape,
                size: stroke.size,
                offset: stroke.offset,
                id: stroke.id,
            }
        };
        matches!(brush.shape.tool, Tool::Clone | Tool::Heal).then_some(brush)
    }
}

#[derive(PartialEq)]
struct Key {
    doc: u64,
    generation: u64,
    id: u64,
    tool: Tool,
    size: usize,
    offset: Option<Point>,
    dims: (usize, usize),
}

pub(crate) struct Live {
    key: Key,
    tiles: Vec<Option<Box<Tile>>>,
    columns: usize,
    pub bounds: Rect,
    pub tint: bool,
    used: usize,
    short_tail: bool,
}

impl Live {
    pub(crate) fn sync(cache: &mut Option<Self>, doc: u64, view: Option<(&Image, &Picture)>) {
        let Some((img, p, brush)) = view.and_then(|(img, p)| Some((img, p, p.preview_brush()?)))
        else {
            *cache = None;
            return;
        };
        let dims = (img.width, img.height);
        let key = Key {
            doc,
            generation: p.generation,
            id: brush.id,
            tool: brush.shape.tool,
            size: brush.size,
            offset: brush.offset,
            dims,
        };
        let points = &brush.shape.points;
        if cache.as_ref().is_some_and(|c| {
            c.key != key || c.used > points.len() || c.short_tail && c.used < points.len()
        }) {
            *cache = None;
        }
        let start = cache.as_ref().map_or(0, |c| c.used);
        if start == points.len() {
            return;
        }
        let tail = &points[start.saturating_sub(1)..];
        let limits = tail.iter().fold((tail[0], tail[0]), |(lo, hi), p| {
            (
                Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                Point::new(hi.x.max(p.x), hi.y.max(p.y)),
            )
        });
        let Ok(Some(r)) = area(key.tool, key.size, dims, limits) else {
            return;
        };
        let columns = img.width.div_ceil(SIDE);
        let preview = cache.get_or_insert_with(|| Self {
            key,
            columns,
            tiles: vec![None; columns * img.height.div_ceil(SIDE)],
            bounds: r,
            tint: brush.offset.is_none(),
            used: 0,
            short_tail: false,
        });
        let old = preview.bounds;
        let x = old.x.min(r.x);
        let y = old.y.min(r.y);
        preview.bounds = Rect {
            x,
            y,
            w: (old.x + old.w).max(r.x + r.w) - x,
            h: (old.y + old.h).max(r.y + r.h) - y,
        };
        // A tiny final segment is valid on release, but the mask builder
        // skips it as jitter if another point arrives. Replay that rare case.
        preview.short_tail =
            tail.len() > 1 && tail[tail.len() - 2].distance(tail[tail.len() - 1]) < 0.25;
        preview.used = points.len();
        let offset = brush.offset.map(Offset::new);
        let mask = Mask::rasterize(r, brush.size, tail, &|| false).unwrap();
        let view = offset.map(|d| {
            let src = d.shifted(r, dims);
            Pixels::presented(img, &p.layers, r, (src != r).then_some(src), &|| false).unwrap()
        });
        for (j, row) in mask.coverage.chunks_exact(r.w).enumerate() {
            for (i, &cov) in row.iter().enumerate() {
                if cov == 0 {
                    continue;
                }
                let (x, y) = (r.x + i, r.y + j);
                let (block, at) = preview.index(x, y);
                let tile =
                    preview.tiles[block].get_or_insert_with(|| Box::new([[0; 5]; SIDE * SIDE]));
                let cell = &mut tile[at];
                if cov <= cell[4] {
                    continue;
                }
                let [red, green, blue, a] = match (offset, &view) {
                    (Some(d), Some(pixels)) => blend(pixels.get(x, y), d.sample(pixels, x, y), cov),
                    _ => {
                        let [red, green, blue, _] = brush.shape.style.color;
                        [red, green, blue, (cov as f32 * 0.45).round() as u8]
                    }
                };
                *cell = [red, green, blue, a, cov];
            }
        }
    }

    #[inline]
    fn index(&self, x: usize, y: usize) -> (usize, usize) {
        (
            y / SIDE * self.columns + x / SIDE,
            y % SIDE * SIDE + x % SIDE,
        )
    }
    pub(crate) fn pixel(&self, x: usize, y: usize) -> Option<Pixel> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        let (block, at) = self.index(x, y);
        let [r, g, b, a, cov] = self.tiles[block].as_ref()?[at];
        (cov > 0).then_some([r, g, b, a])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        formats::image::Mode,
        picture::{Style, Work},
    };
    use std::sync::Arc;

    fn fixture() -> Image {
        Image {
            width: 305,
            height: 93,
            zoom: 0,
            x: 0,
            y: 0,
            mode: Mode::Auto,
            kind: "PNG",
            pixels: (0..305 * 93)
                .map(|i| {
                    [
                        (i * 11) as u8,
                        (i * 3 / 7) as u8,
                        (i * 31) as u8,
                        (i % 253) as u8,
                    ]
                })
                .collect(),
        }
    }

    #[test]
    fn incremental_preview_matches_clone_worker_at_each_prefix_and_after_release() {
        let img = fixture();
        let mut p = Picture {
            editing: true,
            brush: 13,
            ..Default::default()
        };
        let mut layer = Shape::new(Tool::Oval, Style::default(), Point::new(50., 30.));
        layer.style.fill = true;
        layer.extend(Point::new(108., 80.));
        p.place(layer);
        let presented = p.flattened(&img);
        assert_eq!(
            p.presented_pixel(&img, Point::new(76.3, 52.7)),
            presented.pixels[52 * img.width + 76]
        );
        let a = Point::new(27.5, 46.75);
        let mut cache = None;
        for (dx, dy) in [(-16., -1.), (-30.25, 2.375)] {
            p.source = Some(Point::new(a.x + dx, a.y + dy));
            p.source_offset = None;
            p.stroke_id += 1;
            p.draft = Some(Shape::new(Tool::Clone, Style::default(), a));
            for (x, y) in [
                (27.5, 46.75),
                (38., 50.),
                (87., 29.),
                (87.125, 29.),
                (160., 57.),
                (302., 80.),
                (117., 31.),
                (0.5, 1.5),
            ] {
                p.draft.as_mut().unwrap().extend(Point::new(x, y));
                Live::sync(&mut cache, 99, Some((&img, &p)));
                let preview = cache.as_ref().unwrap();
                let mut plain = Picture {
                    brush: p.brush,
                    source: p.source,
                    ..Default::default()
                };
                plain.queue_stroke(p.draft.clone().unwrap()).unwrap();
                let result = plain
                    .plan(99, Arc::new(presented.clone()), Work::Stroke)
                    .run(|| false)
                    .unwrap();
                let mut expected = presented.clone();
                plain.land(&mut expected, result);
                for i in 0..img.pixels.len() {
                    let got = preview
                        .pixel(i % img.width, i / img.width)
                        .unwrap_or(presented.pixels[i]);
                    assert_eq!(
                        got, expected.pixels[i],
                        "offset {dx},{dy} at {x},{y} index {i}"
                    );
                }
            }
            let s = p.draft.take().unwrap();
            p.queue_stroke(s).unwrap();
            let plan = p.plan(99, Arc::new(img.clone()), Work::Stroke);
            Live::sync(&mut cache, 99, Some((&img, &p)));
            assert!(cache.as_ref().unwrap().pixel(27, 46).is_some());
            assert!(plan.run(|| true).is_err());
            p.painting = None;
            Live::sync(&mut cache, 99, Some((&img, &p)));
            assert!(cache.is_none());
        }
    }

    #[test]
    fn spot_mask_is_translucent_and_dropped_when_hidden() {
        let img = fixture();
        let mut p = Picture {
            editing: true,
            brush: 17,
            ..Default::default()
        };
        p.draft = Some(Shape::new(Tool::Heal, p.style, Point::new(32.5, 32.5)));
        let mut cache = None;
        Live::sync(&mut cache, 1, Some((&img, &p)));
        let spot = cache.as_ref().unwrap();
        assert!(spot.tint);
        assert!(spot.pixel(8, 8).is_none());
        assert_eq!(spot.pixel(32, 32).unwrap()[3], 115);
        assert_eq!(spot.tiles.iter().flatten().count(), 4);
        Live::sync(&mut cache, 1, None);
        assert!(cache.is_none());
    }
}
