//! Flat runs of fills and strokes can share one clear layer across cores.
//! Each band paints in document order, with the original device transform.
//! Complex groups and unusually large paths stay with the serial renderer.
use super::{
    Blend, Brush, Budget, Context, Image, Ink, Kind, MAX_DEPTH, Matrix, Node, Rect, Rows, Rule,
    Scan,
};
use crate::{formats::image, vector::Verb};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const MAX_COMMANDS: usize = 32768;
const MAX_VERBS: usize = 262144;
const BAND_VERBS: usize = 8192;
const BAND_EDGES: usize = 32768;

struct Item<'a> {
    node: &'a Node,
    m: Matrix,
    top: usize,
    end: usize,
}
#[derive(Default)]
struct Plan<'a> {
    items: Vec<Item<'a>>,
    commands: usize,
    verbs: usize,
    score: usize,
}
impl<'a> Plan<'a> {
    fn collect(
        &mut self,
        nodes: &'a [Node],
        parent: Matrix,
        view: Rect,
        depth: usize,
        stop: &dyn Fn() -> bool,
    ) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        for node in nodes {
            self.commands += 1;
            // Large grids of simple boxes are cheaper to paint directly.
            if self.commands > MAX_COMMANDS
                || (self.commands == 128 && self.score == 0)
                || node.glyph.is_some()
                || node.hint_underline
                || stop()
            {
                return None;
            }
            let m = parent * node.m;
            if !m.valid() || node.opacity <= 0. || !node.opacity.is_finite() {
                continue;
            }
            let (path, brush, pen) = match &node.op {
                Kind::Group(g)
                    if node.opacity >= 1.
                        && node.blend == Blend::Normal
                        && g.mask.is_none()
                        && g.clip.is_none()
                        && !g.knockout
                        && g.filters.is_empty() =>
                {
                    self.collect(&g.children, m, view, depth + 1, stop)?;
                    continue;
                }
                Kind::Fill(path, brush, _) => (path, brush, None),
                Kind::Stroke(path, brush, p) => (path, brush, Some(p)),
                _ => return None,
            };
            self.verbs += path.0.len();
            if self.verbs > MAX_VERBS || path.0.len() > BAND_VERBS {
                return None;
            }
            let pad = pen.map_or(0., |p| {
                p.width.abs() * p.miter.max(1.) * if p.fixed { 1. } else { m.max_scale() }
            });
            if !pad.is_finite() {
                return None;
            }
            let bounds = path.bounds()?.map(m).pad(1. + pad);
            if !bounds.intersects(view) {
                continue;
            }
            let area = bounds.intersection(view);
            if path.0.len() > 512 && area.h > view.h / 3. {
                return None;
            }
            match brush {
                Brush::Solid(_) => {}
                Brush::Gradient(_) => {
                    self.score = self.score.saturating_add((area.w * area.h) as usize / 128)
                }
                _ => return None,
            }
            if pen.is_some() {
                self.score = self.score.saturating_add(8 * path.0.len());
            } else if path.0.len() > 5 || path.0.iter().any(|v| matches!(v, Verb::Cubic(..))) {
                self.score = self.score.saturating_add(path.0.len());
            }
            self.items.push(Item {
                node,
                m,
                top: area.y as usize,
                end: (area.bottom().ceil() as usize)
                    .saturating_add(1)
                    .min(view.h as usize),
            });
        }
        Some(())
    }
    fn paint(&self, dst: &mut Rows<'_>, height: usize, budget: &mut Budget<'_>) -> Option<()> {
        let mut scan = Scan::default();
        for &Item { node, m, top, end } in &self.items {
            if dst.first >= end || dst.end <= top {
                continue;
            }
            if (budget.stop)() {
                return None;
            }
            let (path, brush, pen, rule) = match &node.op {
                Kind::Fill(path, b, r) => (path, b, None, *r),
                Kind::Stroke(path, b, p) => (path, b, Some(&**p), Rule::Nonzero),
                _ => unreachable!(),
            };
            let ink = match brush {
                Brush::Solid(c) => Ink::Color(*c),
                Brush::Gradient(g) => Ink::Gradient(g, (m * g.transform).inverse()?),
                _ => unreachable!(),
            };
            let contours = path.contours_limited(0.035 / m.max_scale().max(0.0001), BAND_VERBS)?;
            scan.outline(&contours, m, pen, height, BAND_EDGES)?;
            if dst.first <= top {
                // Count geometry once. Check the conservative bounds
                // against the actual flattened geometry, including the
                // empty scan following the last covered row.
                if !budget.spend(2 * scan.edges.len())
                    || scan.edges.iter().any(|e| {
                        (e.first as usize) < top
                            || (end < height && (e.end().ceil() as usize) >= end)
                    })
                {
                    return None;
                }
            }
            if !scan.draw(dst, ink, rule, node.opacity, node.blend, budget) {
                return None;
            }
        }
        Some(())
    }
}
impl Context<'_> {
    pub(super) fn clear_layer(
        &mut self,
        img: &mut Image,
        items: &[Node],
        parent: Matrix,
        depth: usize,
    ) -> bool {
        if depth <= 1
            && self.scan.splits < super::MAX_SPLITS
            && self.fuel >= 8_000_000
            && img.height >= 16
            && image::parallelism() > 1
            && let Some(done) = self.bands(img, items, parent, depth, image::parallelism())
        {
            return done;
        }
        self.draw_nodes(img, items, parent, depth, true)
    }

    fn bands(
        &mut self,
        img: &mut Image,
        items: &[Node],
        parent: Matrix,
        depth: usize,
        workers: usize,
    ) -> Option<bool> {
        let mut plan = Plan::default();
        let (w, h) = (img.width, img.height);
        let view = Rect::new(0., 0., w as f32, h as f32);
        plan.collect(items, parent, view, depth, self.stop)?;
        if plan.score < 2048 {
            return None;
        }
        // Never let speculative work exceed the remaining allowance.
        // On a tight or unbalanced budget restart on the empty canvas
        // so the same prefix is visible as with a single core.
        let overhead = (plan.commands + plan.verbs) as u64;
        let allowance = self.fuel.checked_sub(overhead)? / workers as u64;
        let spent = AtomicUsize::new(0);
        let retry = AtomicBool::new(false);
        let rows = h.div_ceil(workers);
        let jobs = img.pixels.chunks_mut(w * rows).enumerate();
        self.scan.splits += 1;
        let result = image::parallel_bands(jobs, true, self.stop, |(index, pixels), stop| {
            let mut fuel = allowance;
            let first = index * rows;
            let mut dst = Rows {
                first,
                end: first + pixels.len() / w,
                width: w,
                split: false,
                pixels,
            };
            let check = || retry.load(Ordering::Relaxed) || stop();
            let mut budget = Budget {
                fuel: &mut fuel,
                stop: &check,
            };
            if plan.paint(&mut dst, h, &mut budget).is_none() {
                retry.store(true, Ordering::Relaxed);
                return Err("Retry serially");
            }
            spent.fetch_add((allowance - fuel) as usize, Ordering::Relaxed);
            Ok(())
        });
        if result.is_err() {
            img.pixels.fill([0; 4]);
            return (self.stop)().then_some(false);
        }
        self.fuel -= overhead + spent.into_inner() as u64;
        #[cfg(test)]
        {
            self.commands += plan.commands;
        }
        Some(true)
    }
}

// A long plot can have many thousands of vertices spanning the viewport.
// Flatten, expand and sort it only once. Before writing to an existing
// backdrop, prove that even the worst-case scan fits the remaining fuel.
impl super::Prepared<'_> {
    pub(super) fn split(&self, dst: &mut Rows<'_>, budget: &mut Budget<'_>) -> Option<bool> {
        let small = self.edges.len() < 1536;
        if !dst.split
            || self.edges.len() > 131072
            || (small && matches!(self.ink, Ink::Color(_)) && self.blend == Blend::Normal)
            || image::parallelism() == 1
        {
            return None;
        }
        let top = self.edges[0].first as usize;
        let mut end = top;
        let mut visits = 0u64;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for e in self.edges {
            let last = e.end().ceil() as usize;
            visits += (last - e.first as usize) as u64;
            end = end.max(last);
            let x = e.x + (e.end() as f64 - e.first as f64) * e.slope;
            lo = lo.min(e.x.min(x));
            hi = hi.max(e.x.max(x));
        }
        let end = (end + 1).min(dst.end);
        let height = end - top;
        if height < 64
            || lo < -1e6
            || hi > 1e6
            || (small && (hi.min(dst.width as f64) - lo.max(0.)) * (height as f64) < 131072.)
        {
            return None;
        }
        // At each cut spans are disjoint. Their total length is at
        // most the horizontal extent plus rounding slack. Each edge
        // also costs two units for every row it can enter.
        let bound = (super::SAMPLES + super::MAX_CUTS) as u64
            * (2 * visits + height as u64 * ((hi - lo).ceil() as u64 + 5));
        let allowance = *budget.fuel;
        if bound >= allowance {
            return None;
        }
        let spent = AtomicUsize::new(0);
        let w = dst.width;
        let parts = if small { 1 } else { 3 };
        let lines = height.div_ceil(image::parallelism() * parts);
        let jobs = dst.pixels[top * w..end * w]
            .chunks_mut(lines * w)
            .enumerate();
        let result = image::parallel_bands(jobs, true, budget.stop, |(index, pixels), stop| {
            let first = top + index * lines;
            let mut band = Rows {
                first,
                end: first + pixels.len() / w,
                width: w,
                pixels,
                split: false,
            };
            let mut fuel = allowance;
            let mut scratch = super::Sweep::default();
            if !scratch.paint(
                &mut band,
                self,
                None,
                &mut Budget {
                    fuel: &mut fuel,
                    stop,
                },
            ) {
                return Err("Cancelled");
            }
            spent.fetch_add((allowance - fuel) as usize, Ordering::Relaxed);
            Ok(())
        });
        let cost = spent.into_inner() as u64;
        debug_assert!(cost <= bound);
        *budget.fuel = allowance.saturating_sub(cost);
        Some(result.is_ok() && *budget.fuel > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{blank, layer_room};
    use super::*;
    use crate::vector::{Group, Path, Point};

    fn context(stop: &dyn Fn() -> bool, fuel: u64) -> Context<'_> {
        Context {
            stop,
            fuel,
            skipped: 0,
            room: layer_room(197, 149),
            remaining: usize::MAX,
            commands: 0,
            scan: Default::default(),
            glyphs: Default::default(),
        }
    }
    fn shapes() -> Vec<Node> {
        let mut nodes = vec![Node::fill(
            Path::rect(Rect::new(0., 0., 197., 149.)),
            [9, 10, 11, 255],
        )];
        for i in 0..96 {
            let x = (i * 61 % 171) as f32 - 6.25;
            let y = (i * 37 % 153) as f32 - 7.75;
            let p = Path::ellipse(Point::new(x, y), 11.3, 17.1);
            let color = [i as u8, 112, 36, 179];
            let mut line = Node::stroke(p.clone(), color, 1.65);
            line.blend = Blend::Multiply;
            nodes.push(Node::group([Node::fill(p, color).alpha(0.57), line]));
        }
        // Empty rows in a single compound path. Some bands contain
        // only the trailing empty pass or a gap between the two parts.
        for y in [1., 22.25, 34., 47., 72.875] {
            let mut a = Path::rect(Rect::new(12., y, 50., 3.));
            a.0.extend(Path::rect(Rect::new(20., 139., 22., 12.)).0);
            nodes.push(Node::fill(a, [14, 150, 190, 173]));
        }
        nodes
    }
    #[test]
    fn splitting_a_layer_preserves_samples_commands_and_fuel() {
        let items = shapes();
        let mut expected = blank(197, 149, [0; 4]);
        let initial = 120_000_000;
        let mut serial = context(&|| false, initial);
        assert!(serial.draw(&mut expected, &items, Matrix::ID, 1));
        for workers in 2..=4 {
            let mut image = blank(197, 149, [0; 4]);
            let mut cx = context(&|| false, initial);
            assert_eq!(
                cx.bands(&mut image, &items, Matrix::ID, 1, workers),
                Some(true)
            );
            assert_eq!(
                (cx.fuel, cx.commands, cx.skipped),
                (serial.fuel, serial.commands, 0)
            );
            assert!(image.pixels == expected.pixels);
        }
    }
    #[test]
    fn one_large_path_shares_sorted_edges_without_moving_samples_or_fuel() {
        let draw = |split, fuel| {
            let mut img = blank(213, 199, [59, 32, 143, 178]);
            let mut rows = Rows::all(&mut img);
            rows.split = split;
            let mut scan = Scan::default();
            for i in 0..1024 {
                let x = ((i * 13) % 211) as f32;
                let y = ((i * 31) % 183) as f32;
                scan.edge(Point::new(x, y), Point::new(x + 0.6, y + 7.5), 199);
                scan.edge(Point::new(x + 1., y + 7.5), Point::new(x + 0.5, y), 199);
            }
            let mut left = fuel;
            let ok = scan.draw(
                &mut rows,
                Ink::Color([7, 3, 13, 233]),
                Rule::EvenOdd,
                0.6,
                Blend::Normal,
                &mut Budget {
                    fuel: &mut left,
                    stop: &|| false,
                },
            );
            (img.pixels, ok, left, scan.splits)
        };
        for fuel in [2000, 120_000_000] {
            let (a, ok, left, _) = draw(false, fuel);
            let (b, done, remaining, splits) = draw(true, fuel);
            assert_eq!((ok, left), (done, remaining));
            assert!(a == b);
            assert_eq!(splits, usize::from(image::parallelism() > 1 && fuel > 2000));
        }
    }

    #[test]
    fn tight_budgets_and_effects_leave_a_clean_serial_fallback() {
        let mut items = shapes();
        let mut image = blank(197, 149, [0; 4]);
        let mut cx = context(&|| false, 20_000);
        assert_eq!(cx.bands(&mut image, &items, Matrix::ID, 1, 4), None);
        assert_eq!((cx.fuel, cx.commands, cx.skipped), (20_000, 0, 0));
        assert!(image.pixels.iter().all(|p| *p == [0; 4]));
        items.push(Node::new(Kind::Group(Group {
            mask: Some((Vec::new().into(), false)),
            ..Group::default()
        })));
        let mut cx = context(&|| false, 120_000_000);
        assert_eq!(cx.bands(&mut image, &items, Matrix::ID, 1, 4), None);
        assert!(image.pixels.iter().all(|p| *p == [0; 4]));
    }
}
