//! Integrate uncrossed edge pairs over the actual height intervals of
//! a row. Never approximate a change of winding by averaging windings.
use super::{Edge, Rule};
const MAX: usize = 16;

#[derive(Copy, Clone, Default)]
struct Line {
    start: f64,
    end: f64,
    positive: bool,
}
impl Line {
    fn interval(self) -> (f64, f64) {
        (self.start.min(self.end), self.start.max(self.end))
    }
}

// Integral from 0 to 1 of clamp(x(t)-i, 0, 1). The value is the area
// of a pixel left of an edge whose two x-coordinates are lo and hi.
#[inline(always)]
fn left_of((lo, hi): (f64, f64), i: f64) -> f64 {
    if hi <= i {
        return 0.;
    }
    if lo >= i + 1. {
        return 1.;
    }
    if lo >= i {
        if hi <= i + 1. {
            return (lo + hi) * 0.5 - i;
        }
        let t = i + 1. - lo;
        1. - 0.5 * t * t / (hi - lo)
    } else if hi <= i + 1. {
        let t = hi - i;
        0.5 * t * t / (hi - lo)
    } else {
        (hi - i - 0.5) / (hi - lo)
    }
}

fn trapezoid(
    row: &mut [f32],
    height: f64,
    left: Line,
    right: Line,
    l: &mut usize,
    r: &mut usize,
) -> Option<usize> {
    let a = left.interval();
    let b = right.interval();
    let floor = |v: f64| (v as i32).max(0) as usize;
    let ceil = |v: f64| {
        let k = floor(v);
        k + usize::from(v > k as i32 as f64)
    };
    let first = floor(a.0).min(row.len());
    let end = ceil(b.1).min(row.len());
    if end <= first {
        return Some(0);
    }
    if end - first > 4096 {
        return None;
    }
    *l = (*l).min(first);
    *r = (*r).max(end);
    let x = ceil(a.1).clamp(first, end);
    let y = floor(b.0).clamp(first, end);
    if x <= y {
        for (k, v) in row[first..x].iter_mut().enumerate() {
            *v += (height * (1. - left_of(a, (first + k) as f64))) as f32;
        }
        for v in &mut row[x..y] {
            *v += height as f32;
        }
        for (k, v) in row[y..end].iter_mut().enumerate() {
            *v += (height * left_of(b, (y + k) as f64)) as f32;
        }
    } else {
        for (k, v) in row[first..end].iter_mut().enumerate() {
            let i = (k + first) as f64;
            *v += (height * (left_of(b, i) - left_of(a, i))) as f32;
        }
    }
    Some(end - first)
}

#[inline]
fn project(e: &Edge, a: f32, b: f32) -> Option<Line> {
    let x = |t: f32| e.x + (t as f64 - e.first as f64) * e.slope;
    let line = Line {
        start: x(a),
        end: x(b),
        positive: e.forward(),
    };
    (line.start.abs() <= 1e6 && line.end.abs() <= 1e6).then_some(line)
}
#[inline]
fn pair(
    row: &mut [f32],
    height: f64,
    a: Line,
    b: Line,
    l: &mut usize,
    r: &mut usize,
) -> Option<usize> {
    if a.start <= b.start && a.end <= b.end {
        trapezoid(row, height, a, b, l, r)
    } else if b.start <= a.start && b.end <= a.end {
        trapezoid(row, height, b, a, l, r)
    } else {
        None
    }
}
pub(super) fn row(
    edges: &[Edge],
    active: &[u32],
    pixels: &mut [f32],
    top: f32,
    rule: Rule,
    l: &mut usize,
    r: &mut usize,
) -> Option<usize> {
    let bottom = top + 1.;
    if !(2..=MAX).contains(&active.len()) {
        return None;
    }
    if let &[a, b] = active {
        let (a, b) = (&edges[a as usize], &edges[b as usize]);
        if a.slope == 0. && b.slope == 0. {
            return None;
        }
        let lo = top.max(a.first).max(b.first);
        let hi = bottom.min(a.end()).min(b.end());
        if hi <= lo || (rule == Rule::Nonzero && a.forward() == b.forward()) {
            return Some(5);
        }
        return Some(
            5 + pair(
                pixels,
                (hi - lo) as f64,
                project(a, lo, hi)?,
                project(b, lo, hi)?,
                l,
                r,
            )?,
        );
    }
    if active.iter().all(|&i| edges[i as usize].slope == 0.) {
        return None;
    }
    let mut live = [0u32; MAX];
    let (mut len, mut next) = (0, 0);
    let mut lines = [Line::default(); MAX];
    let mut cost = 0;
    let mut room = super::SAMPLES + super::MAX_CUTS;
    let mut a = top;
    while a < bottom {
        let mut b = bottom;
        while next < active.len() {
            let idx = active[next];
            let e = &edges[idx as usize];
            if e.first > a {
                b = e.first;
                break;
            }
            live[len] = idx;
            len += 1;
            next += 1;
        }
        for &index in &live[..len] {
            b = b.min(edges[index as usize].end());
        }
        cost += 2 * active.len() + 1;
        if len == 2 {
            let x = &edges[live[0] as usize];
            let y = &edges[live[1] as usize];
            if rule == Rule::EvenOdd || x.forward() != y.forward() {
                room = room.checked_sub(1)?;
                cost += pair(
                    pixels,
                    (b - a) as f64,
                    project(x, a, b)?,
                    project(y, a, b)?,
                    l,
                    r,
                )?;
            }
        } else if len > 2 {
            for (i, &index) in live[..len].iter().enumerate() {
                let e = &edges[index as usize];
                let line = project(e, a, b)?;
                let mut j = i;
                while j > 0 && lines[j - 1].start + lines[j - 1].end > line.start + line.end {
                    lines[j] = lines[j - 1];
                    j -= 1;
                }
                lines[j] = line;
            }
            let sorted = &lines[..len];
            if sorted
                .windows(2)
                .any(|p| p[0].start > p[1].start || p[0].end > p[1].end)
            {
                return None;
            }
            let mut start = Line::default();
            let mut level = 0;
            for &[x, y] in sorted.as_chunks::<2>().0 {
                if level == 0 {
                    start = x;
                }
                if rule == Rule::Nonzero {
                    level += i32::from(x.positive) + i32::from(y.positive) - 1;
                }
                if level == 0 {
                    room = room.checked_sub(1)?;
                    cost += trapezoid(pixels, (b - a) as f64, start, y, l, r)?;
                }
            }
        }
        if cost > 8192 {
            return None;
        }
        if b >= bottom {
            break;
        }
        let mut n = 0;
        for i in 0..len {
            let index = live[i];
            if edges[index as usize].end() > b {
                live[n] = index;
                n += 1;
            }
        }
        len = n;
        a = b;
    }
    Some(cost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::{Point, raster::Scan};

    fn line(a: f64, b: f64) -> Line {
        Line {
            start: a,
            end: b,
            positive: true,
        }
    }

    #[test]
    fn trapezoids_integrate_clipping_and_two_sloping_sides_in_one_pixel() {
        for (left, right, expected) in [
            (line(0., 0.), line(0., 2.), [0.75, 0.25, 0., 0.]),
            (line(0., 1.), line(1., 2.), [0.5, 0.5, 0., 0.]),
            (line(-1., 1.), line(-0.5, 1.5), [0.25, 0.0625, 0., 0.]),
            (line(0.125, 0.625), line(0.25, 0.75), [0.125, 0., 0., 0.]),
            (line(-5., -4.), line(6., 5.), [1., 1., 1., 1.]),
            (line(1., 1.), line(1., 1.), [0.; 4]),
        ] {
            let mut dst = [0.; 4];
            let (mut l, mut r) = (4, 0);
            assert!(pair(&mut dst, 1., left, right, &mut l, &mut r).is_some());
            assert_eq!(dst, expected);
        }
    }
    #[test]
    fn the_caller_resolves_self_intersections_and_dense_rows_by_sampling() {
        let mut s = Scan::default();
        for (a, b) in [(0., 3.), (3., 0.)] {
            s.edge(Point::new(a, 0.), Point::new(b, 1.), 1);
        }
        let mut pixels = [0.; 3];
        for ids in [&[0, 1][..], &[0; MAX + 1][..]] {
            assert_eq!(
                row(
                    &s.edges,
                    ids,
                    &mut pixels,
                    0.,
                    Rule::EvenOdd,
                    &mut 3,
                    &mut 0
                ),
                None
            );
        }
    }
}
