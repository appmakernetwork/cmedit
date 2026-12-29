//! Retouch operates on immutable samples. A worker computes a reversible
//! patch for the clipped stroke, never a sequence of destructive dabs.
use super::{Image, Patch, Picture, Pixel, Point, Shape, Tool};
use crate::dialog::Rect;

mod filter;
mod heal;
mod layers;
mod live;
pub(crate) use live::Live;
mod mask;
use layers::Pixels;
pub(super) use layers::{Applied, Edits};
mod sample;
mod solver;
mod spot;

const MAX_PATCH: usize = 4 * 1024 * 1024;
const MAX_DOMAIN: usize = 1_600_000;
pub(super) const MAX_POINTS: usize = 100_000;
const HARDNESS: f64 = 0.55;
const CLONE_LIMIT: &str =
    "Clone strokes are limited to about 2048×2048 pixels. Release and start another stroke";
const HEAL_LIMIT: &str =
    "Heal strokes are limited to about 1264×1264 pixels. Release and start another stroke";

#[derive(Debug)]
pub(crate) struct Stroke {
    id: u64,
    shape: Shape,
    tip: Tip,
    offset: Option<Point>,
}

impl Picture {
    /// The first press only proposes alignment. Esc or a refused job
    /// leaves the pin at its original source point.
    pub(crate) fn retouch_offset(&self, start: Point) -> Option<Point> {
        self.source.map(|p| {
            self.source_offset
                .unwrap_or_else(|| Point::new(p.x - start.x, p.y - start.y))
        })
    }

    /// Capture the brush and alignment at release. Pending strokes sample the
    /// new image after each previous stroke lands, using their own settings.
    pub(crate) fn brush_tip(&self) -> Tip {
        Tip {
            diameter: self.brush.clamp(1, 250) as f64 / self.stroke_den.max(1) as f64,
            hardness: HARDNESS,
        }
    }
    pub fn queue_stroke(&mut self, shape: Shape) -> Result<(), &'static str> {
        if self.strokes.len() >= 8 {
            return Err("Brush queue full — wait for strokes to finish");
        }
        if !shape.tool.retouch() || shape.points.is_empty() || shape.points.len() > MAX_POINTS {
            return Err("Invalid retouch stroke");
        }
        if shape
            .points
            .iter()
            .any(|p| !p.x.is_finite() || !p.y.is_finite())
        {
            return Err("Retouch stroke has invalid coordinates");
        }
        let offset = if matches!(shape.tool, Tool::Clone | Tool::Heal) {
            let aligned = self.retouch_offset(shape.a());
            if aligned.is_none() && shape.tool == Tool::Clone {
                return Err("Alt+click sets the source");
            }
            if aligned.is_some_and(|p| !p.x.is_finite() || !p.y.is_finite()) {
                return Err("Retouch source offset is invalid");
            }
            aligned
        } else {
            None
        };
        self.strokes.push_back(Stroke {
            id: self.stroke_id,
            shape,
            tip: self.brush_tip(),
            offset,
        });
        Ok(())
    }
}

/// Capture the brush falloff with each queued stroke. Preview, bounds
/// and final rasterisation must use the same pair of radii.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tip {
    diameter: f64,
    hardness: f64,
}
impl From<usize> for Tip {
    fn from(size: usize) -> Self {
        Self {
            diameter: size as f64,
            hardness: HARDNESS,
        }
    }
}
impl Tip {
    fn radius(self) -> f64 {
        (self.diameter * 0.5).max(1.)
    }
    fn radii(self) -> Result<(f64, f64), &'static str> {
        if !(self.diameter > 0. && self.diameter <= 1024. && (0.0..=1.0).contains(&self.hardness)) {
            return Err("Invalid brush size or hardness");
        }
        let r = self.radius();
        Ok((self.hardness * (r - 0.5), r + self.hardness * 0.5))
    }
}

fn expand(r: Rect, dx: usize, dy: usize, (w, h): (usize, usize)) -> Rect {
    let x = r.x.saturating_sub(dx);
    let y = r.y.saturating_sub(dy);
    Rect {
        x,
        y,
        w: w.min(r.x + r.w + dx) - x,
        h: h.min(r.y + r.h + dy) - y,
    }
}

/// Half-open image coordinates. The last centre of a brush's bounding
/// box is inclusive. Filters instead have exact rectangular edges.
pub(crate) fn area(
    tool: Tool,
    tip: impl Into<Tip>,
    dims: (usize, usize),
    (a, b): (Point, Point),
) -> Result<Option<Rect>, &'static str> {
    let (_, r) = tip.into().radii()?;
    let filter = matches!(tool, Tool::Blur | Tool::Pixelate);
    let axis = |lo: f32, hi: f32, len: usize| {
        if filter {
            return (
                (lo.floor() as usize).min(len),
                (hi.ceil() as usize).min(len),
            );
        }
        let right = hi as f64 + r;
        let start = (lo as f64 - r).floor() as usize;
        let end = if right <= 0. {
            0
        } else {
            (right.floor() as usize).saturating_add(1).min(len)
        };
        (start, end)
    };
    let (x, x1) = axis(a.x, b.x, dims.0);
    let (y, y1) = axis(a.y, b.y, dims.1);
    if x >= x1 || y >= y1 {
        return Ok(None);
    }
    let r = Rect {
        x,
        y,
        w: x1 - x,
        h: y1 - y,
    };
    if tool == Tool::Heal {
        let dom = expand(r, 1, 1, dims);
        if dom.w > MAX_DOMAIN / dom.h {
            return Err(HEAL_LIMIT);
        }
    } else if r.w > MAX_PATCH / r.h {
        return Err(if filter {
            "Select a smaller rectangle (maximum 4 megapixels)"
        } else {
            CLONE_LIMIT
        });
    }
    Ok(Some(r))
}

type Stop<'a> = &'a dyn Fn() -> bool;
fn check(stop: Stop<'_>) -> Result<(), &'static str> {
    if stop() { Err("Cancelled") } else { Ok(()) }
}

struct Mask {
    rect: Rect,
    coverage: Vec<u8>,
}

impl Stroke {
    fn area(&self, base: &Image) -> Result<Option<Rect>, &'static str> {
        if base.width.checked_mul(base.height) != Some(base.pixels.len()) || base.pixels.is_empty()
        {
            return Err("Picture pixel buffer has an unexpected size");
        }
        area(
            self.shape.tool,
            self.tip,
            (base.width, base.height),
            self.shape.bounds(),
        )
    }

    fn apply(&self, dest: &Pixels<'_>, rect: Rect, stop: Stop<'_>) -> Result<Patch, &'static str> {
        if matches!(self.shape.tool, Tool::Blur | Tool::Pixelate) {
            return filter::patch(
                dest,
                rect,
                self.shape.tool,
                self.tip.diameter.max(1.) as usize,
                stop,
            );
        }
        let mask = Mask::rasterize(rect, self.tip, &self.shape.points, stop)?;
        let offset = self.offset.map(sample::Offset::new);
        match self.shape.tool {
            Tool::Clone => mask.clone_patch(dest, offset.ok_or("Alt+click sets the source")?, stop),
            Tool::Heal => mask.heal(dest, offset, stop),
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_before_checking_the_padded_domain() {
        let pt = |p: f32| Point::new(p, p);
        let bounds = (pt(0.), pt(2300.));
        assert!(area(Tool::Clone, 40, (4096, 4096), bounds).is_err());
        assert!(area(Tool::Pixelate, 40, (4096, 4096), bounds).is_err());
        assert!(area(Tool::Heal, 250, (4096, 4096), (pt(120.), pt(120.))).is_ok());
        assert!(area(Tool::Heal, 1, (4096, 4096), (pt(100.), pt(1361.))).is_err());
        assert!(area(Tool::Heal, 1, (1264, 1264), bounds).is_ok());
        assert_eq!(
            area(Tool::Clone, 16, (255, 61), (pt(1e30), pt(1e30))).unwrap(),
            None
        );
    }

    #[test]
    fn a_single_subpixel_dab_has_a_symmetric_soft_edge() {
        let centre = Point::new(6.5, 6.5);
        let rect = area(Tool::Clone, 8, (13, 13), (centre, centre))
            .unwrap()
            .unwrap();
        let mask = Mask::rasterize(rect, 8, &[centre], &|| false).unwrap();
        assert_eq!(mask.at(6, 6), 255);
        assert!(mask.at(6, 9) > 0 && mask.at(6, 9) < 255);
        assert_eq!(mask.at(3, 6), mask.at(6, 9));
        assert_eq!(mask.at(1, 6), 0);
    }
}

#[cfg(test)]
#[path = "../../../tests/original/retouch.rs"]
pub(crate) mod original_retouch;
