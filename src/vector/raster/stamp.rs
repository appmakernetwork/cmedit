//! Reuse the coverage of small, repeated shapes within one render.
//! Store neither colours nor paths. An approximate match is never used
//! for drawing, only to decide whether to try recording a new mask.
use super::{Blend, Budget, Edge, Pixel, Rows, Rule};

const MAX_EDGES: usize = 1024;
const MAX_AREA: usize = 4096;

const MAX_BYTES: usize = 256 * 1024;
const MAX_MASKS: usize = 48;
type Key = (usize, u64, Rule);

#[derive(Default)]
pub(super) struct Cache {
    masks: Vec<Mask>,
    recent: [Key; 2],
    bytes: usize,
}
#[derive(Default)]
struct Mask {
    key: Key,
    edges: Vec<Edge>,
    coverage: Vec<f32>,
    x: usize,
    y: usize,
    width: usize,
    cost: u64,
}
impl Mask {
    fn bytes(&self) -> usize {
        self.edges.capacity() * size_of::<Edge>() + self.coverage.capacity() * size_of::<f32>()
    }
    fn begin(&mut self, edges: &[Edge], dst: &Rows<'_>) -> bool {
        let (mut x, mut right, mut top, mut bottom) =
            (dst.width as f64, 0f64, dst.end as f32, 0f32);
        for e in edges {
            let end = e.x + (e.end() as f64 - e.first as f64) * e.slope;
            x = x.min(e.x.min(end));
            right = right.max(e.x.max(end));
            top = top.min(e.first);
            bottom = bottom.max(e.end());
        }
        if x < 2.
            || right + 1. >= dst.width as f64
            || top < dst.first.max(1) as f32
            || bottom > (dst.end - 1) as f32
        {
            return false;
        }
        let left = x as usize - 1;
        let end = right as usize + 2;
        let width = end - left;
        let height = bottom.ceil() as usize - top as usize;
        if width > MAX_AREA / height {
            return false;
        }
        self.x = left;
        self.y = top as usize;
        self.width = width;
        self.edges.clear();
        self.edges.extend_from_slice(edges);
        self.coverage.clear();
        self.coverage.resize(width * height, 0.);
        self.cost = 0;
        true
    }

    fn origin(&self, edges: &[Edge], dst: &Rows<'_>) -> Option<(usize, usize)> {
        let old = self.edges.first()?;
        let dx = edges[0].x - old.x;
        let dy = edges[0].first as f64 - old.first as f64;
        if dx.fract() != 0. || dy.fract() != 0. {
            return None;
        }
        let x = self.x.checked_add_signed(dx as isize)?;
        let y = self.y.checked_add_signed(dy as isize)?;
        // Keep the same horizontal floating-point spacing throughout
        // the entire shape. Rounding intersections to f32 then moves
        // by exactly dx. Heights and differences of the clipped f32
        // ordinates in [1, 65536] are exact in f64.
        if x == 0
            || y < dst.first.max(1)
            || x + self.width > dst.width
            || y + self.coverage.len() / self.width >= dst.end
            || (x != self.x
                && (x.ilog2() != self.x.ilog2()
                    || (x + self.width).ilog2() != x.ilog2()
                    || (self.x + self.width).ilog2() != self.x.ilog2()))
        {
            return None;
        }
        edges
            .iter()
            .zip(&self.edges)
            .all(|(b, a)| {
                b.x == a.x + dx
                    && b.first as f64 == a.first as f64 + dy
                    && b.end() as f64 == a.end() as f64 + dy
                    && a.slope == b.slope
                    && a.forward() == b.forward()
            })
            .then_some((x, y))
    }
    fn paint(
        &self,
        dst: &mut Rows<'_>,
        (x, y): (usize, usize),
        color: Pixel,
        blend: Blend,
        opacity: f32,
    ) {
        for (j, line) in self.coverage.chunks_exact(self.width).enumerate() {
            for (d, &weight) in dst.row(y + j)[x..x + self.width].iter_mut().zip(line) {
                if weight > 0. {
                    blend.over(d, color, weight * opacity);
                }
            }
        }
    }
}

pub(super) enum Action {
    Hit(bool),
    Record(usize),
    Skip,
}
impl Cache {
    pub(super) fn prepare(
        &mut self,
        edges: &[Edge],
        rule: Rule,
        dst: &mut Rows<'_>,
        ink: (Pixel, Blend, f32),
        budget: &mut Budget<'_>,
    ) -> Action {
        if !(8..=MAX_EDGES).contains(&edges.len()) {
            return Action::Skip;
        }
        let key = (edges.len(), edges[0].slope.to_bits(), rule);
        let mut likely = self.recent.contains(&key);
        self.recent = [key, self.recent[0]];
        for (i, m) in self.masks.iter().enumerate() {
            if m.key != key || m.cost == 0 {
                continue;
            }
            likely = true;
            if let Some(origin) = m.origin(edges, dst) {
                if m.cost >= *budget.fuel {
                    return Action::Skip;
                }
                let mut cost = m.cost;
                while cost > 0 {
                    let chunk = cost.min(16384);
                    if !budget.spend(chunk as usize) {
                        return Action::Hit(false);
                    }
                    cost -= chunk;
                }
                m.paint(dst, origin, ink.0, ink.1, ink.2);
                self.masks[..=i].rotate_right(1);
                return Action::Hit(true);
            }
        }
        if !likely {
            return Action::Skip;
        }
        let mut m = Mask {
            key,
            ..Mask::default()
        };
        if !m.begin(edges, dst) {
            return Action::Skip;
        }
        self.bytes += m.bytes();
        while self.bytes > MAX_BYTES || self.masks.len() >= MAX_MASKS {
            self.bytes -= self.masks.pop().unwrap().bytes();
        }
        self.masks.insert(0, m);
        Action::Record(0)
    }
    pub(super) fn save(&mut self, slot: usize, left: usize, y: usize, line: &[f32]) {
        let m = &mut self.masks[slot];
        let i = (y - m.y) * m.width + left - m.x;
        m.coverage[i..i + line.len()].copy_from_slice(line);
    }
    pub(super) fn finish(&mut self, slot: usize, cost: u64) {
        self.masks[slot].cost = cost;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Ink, Scan, blank};
    use super::*;
    use crate::vector::Point;

    fn shape(scan: &mut Scan, x: f32, y: f32, mutate: bool) {
        scan.edges.clear();
        let mut prev = Point::new(x, y + 3.);
        for (i, (dx, dy)) in [
            (1., 1.),
            (5., 2.),
            (8., 0.),
            (10., 3.),
            (7., 6.),
            (8., 12.),
            (2., 7.),
            (0., 3.),
        ]
        .into_iter()
        .enumerate()
        {
            let p = Point::new(x + dx + if mutate && i == 5 { 0.125 } else { 0. }, y + dy);
            scan.edge(prev, p, 96);
            prev = p;
        }
    }
    #[test]
    fn reuse_checks_all_edges_and_the_horizontal_rounding_interval() {
        let mut scan = Scan::default();
        let mut image = blank(160, 96, [0; 4]);
        let mut dst = Rows::all(&mut image);
        let draw = |scan: &mut Scan, dst: &mut Rows<'_>, rule, color, opacity, mut fuel| {
            let ok = scan.draw(
                dst,
                Ink::Color(color),
                rule,
                opacity,
                Blend::Normal,
                &mut Budget {
                    fuel: &mut fuel,
                    stop: &|| false,
                },
            );
            (ok, fuel)
        };
        for x in [66., 72.] {
            shape(&mut scan, x, 12., false);
            assert!(
                draw(
                    &mut scan,
                    &mut dst,
                    Rule::Nonzero,
                    [4, 65, 27, 255],
                    1.,
                    100000
                )
                .0
            );
        }
        let m = &scan.stamps.masks[0];
        assert!(m.cost > 0);
        let mut other = Scan::default();
        for (x, y, mutate, reuse) in [
            (88., 64., false, true),
            (124., 22., false, false),
            (136., 32., false, false),
            (94.125, 42., false, false),
            (94., 42.5, false, false),
            (94., 48., true, false),
        ] {
            shape(&mut other, x, y, mutate);
            assert_eq!(m.origin(&other.edges, &dst).is_some(), reuse);
        }
        for (rule, fuel) in [
            (Rule::Nonzero, 100000),
            (Rule::Nonzero, 64),
            (Rule::EvenOdd, 100000),
        ] {
            let mut actual = blank(160, 96, [16, 33, 55, 211]);
            let mut expected = actual.clone();
            let mut ordinary = Scan::default();
            shape(&mut scan, 88., 64., false);
            shape(&mut ordinary, 88., 64., false);
            let run = |scan: &mut Scan, image: &mut super::super::Image| {
                draw(
                    scan,
                    &mut Rows::all(image),
                    rule,
                    [129, 4, 3, 139],
                    0.8,
                    fuel,
                )
            };
            assert_eq!(
                run(&mut scan, &mut actual),
                run(&mut ordinary, &mut expected)
            );
            assert!(
                actual.pixels == expected.pixels,
                "{rule:?} with {fuel} units"
            );
        }
    }
}
