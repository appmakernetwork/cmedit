//! SVG numbers, transformations and compact path data. Stop at the first
//! incomplete segment and keep the already constructed prefix.
use crate::vector::{Matrix, Path, Point};
use std::f32::consts::{FRAC_PI_2, TAU};

fn trim(s: &str) -> &str {
    s.trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace())
}
pub(super) fn number(s: &mut &str) -> Option<f32> {
    let src = trim(s);
    let b = src.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let start = i;
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1
    }
    let mut digits = i - start;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let dec = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1
        }
        digits += i - dec;
    }
    if digits == 0 {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let j = i + 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            i = j + 1;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1
            }
        }
    }
    if i > 128 {
        return None;
    }
    let n = src[..i].parse::<f32>().ok()?;
    if !n.is_finite() {
        return None;
    }
    *s = &src[i..];
    Some(n)
}
pub(super) fn list(mut s: &str, limit: usize) -> Vec<f32> {
    std::iter::from_fn(|| number(&mut s)).take(limit).collect()
}
fn xy(s: &mut &str) -> Option<Point> {
    Some(Point::new(number(s)?, number(s)?))
}
pub(super) fn points(mut s: &str) -> Vec<Point> {
    std::iter::from_fn(|| xy(&mut s)).take(500_000).collect()
}
fn flag(s: &mut &str) -> Option<bool> {
    let src = trim(s);
    let b = match src.as_bytes().first()? {
        b'0' => false,
        b'1' => true,
        _ => return None,
    };
    *s = &src[1..];
    Some(b)
}
pub fn transform(mut s: &str) -> Option<Matrix> {
    let mut m = Matrix::ID;
    while !trim(s).is_empty() {
        let (name, body) = trim(s).split_once('(')?;
        let (mut args, tail) = body.split_once(')')?;
        let v: Vec<_> = std::iter::from_fn(|| number(&mut args)).take(7).collect();
        if !trim(args).is_empty() {
            return None;
        }
        let next = match (name.trim_end(), v.as_slice()) {
            ("matrix", [a, b, c, d, x, y]) => Matrix(*a, *b, *c, *d, *x, *y),
            ("translate", [x]) => Matrix::translate(*x, 0.),
            ("translate", [x, y]) => Matrix::translate(*x, *y),
            ("scale", [x]) => Matrix::scale(*x, *x),
            ("scale", [x, y]) => Matrix::scale(*x, *y),
            ("rotate", [a]) => Matrix::rotate(a.to_radians()),
            ("rotate", [a, x, y]) => Matrix::rotate(a.to_radians()).around(Point::new(*x, *y)),
            ("skewX", [a]) => Matrix(1., 0., a.to_radians().tan(), 1., 0., 0.),
            ("skewY", [a]) => Matrix(1., a.to_radians().tan(), 0., 1., 0., 0.),
            _ => return None,
        };
        m = m * next;
        if !m.valid() {
            return None;
        }
        s = tail;
    }
    Some(m)
}

// Solve the endpoint-parameterised arc on a unit circle, then transform
// each cubic once. Force its final point to avoid seams on closed paths.
fn arc(path: &mut Path, p: Point, end: Point, r: Point, angle: f32, large: bool, sweep: bool) {
    if p == end {
        return;
    }
    let (rx, ry) = (r.x.abs(), r.y.abs());
    if rx == 0. || ry == 0. {
        path.line(end);
        return;
    }
    let rotation = Matrix::rotate(angle.to_radians());
    let back = Matrix::scale(1. / rx, 1. / ry) * Matrix::rotate(-angle.to_radians());
    let half = back.map((p - end) * 0.5);
    let len = half.length();
    if len < 1e-12 || !len.is_finite() {
        path.line(end);
        return;
    }
    let scale = len.max(1.);
    let unit = half * (1. / scale);
    let offset = unit.normal().unit()
        * ((1. - len * len).max(0.).sqrt() * if large == sweep { 1. } else { -1. });
    let (a, b) = (unit - offset, unit * (-1.) - offset);
    let from = a.y.atan2(a.x);
    let mut delta = a.cross(b).atan2(a.dot(b));
    if sweep && delta < 0. {
        delta += TAU
    }
    if !sweep && delta > 0. {
        delta -= TAU
    }
    let count = (delta.abs() / FRAC_PI_2 - 1e-6).ceil().clamp(1., 4.) as usize;
    let step = delta / count as f32;
    let k = 4. / 3. * (step * 0.25).tan();
    let m = rotation * Matrix::scale(rx * scale, ry * scale);
    let center = (p + end) * 0.5 + m.map(offset);
    let mut prev = a;
    for i in 1..=count {
        let (sn, cs) = (from + step * i as f32).sin_cos();
        let cur = Point::new(cs, sn);
        path.cubic(
            center + m.map(prev + prev.normal() * k),
            center + m.map(cur - cur.normal() * k),
            if i == count { end } else { center + m.map(cur) },
        );
        prev = cur;
    }
}

pub fn data(s: &str) -> Path {
    with_arcs(s).0
}
pub(super) fn with_arcs(mut s: &str) -> (Path, Vec<usize>) {
    let mut skip = vec![];
    let mut path = Path::default();
    let zero = Point::new(0., 0.);
    let (mut at, mut start, mut cubic, mut quad) = (zero, zero, None, None);
    let mut cmd = 0;
    let mut closed = false;
    while path.0.len() < 500_000 {
        s = trim(s);
        let Some(c) = s.as_bytes().first().copied() else {
            break;
        };
        if c.is_ascii_alphabetic() {
            cmd = c;
            s = &s[1..]
        }
        let op = cmd.to_ascii_uppercase();
        if path.0.is_empty() && op != b'M' {
            break;
        }
        if op == b'Z' {
            path.close();
            at = start;
            cmd = 0;
            closed = true;
            cubic = None;
            quad = None;
            continue;
        }
        let origin = if cmd.is_ascii_lowercase() { at } else { zero };
        let (last_c, last_q) = (cubic.take(), quad.take());
        let before = path.0.len();
        let mut segment = || -> Option<Point> {
            if closed && op != b'M' {
                path.mov(at)
            }
            let p = match op {
                b'M' => {
                    let p = origin + xy(&mut s)?;
                    path.mov(p);
                    start = p;
                    cmd = if cmd == b'm' { b'l' } else { b'L' };
                    p
                }
                b'L' | b'H' | b'V' => {
                    let p = match op {
                        b'H' => Point::new(origin.x + number(&mut s)?, at.y),
                        b'V' => Point::new(at.x, origin.y + number(&mut s)?),
                        _ => origin + xy(&mut s)?,
                    };
                    path.line(p);
                    p
                }
                b'C' | b'S' => {
                    let a = if op == b'C' {
                        origin + xy(&mut s)?
                    } else {
                        at * 2. - last_c.unwrap_or(at)
                    };
                    let b = origin + xy(&mut s)?;
                    let end = origin + xy(&mut s)?;
                    path.cubic(a, b, end);
                    cubic = Some(b);
                    end
                }
                b'Q' | b'T' => {
                    let a = if op == b'Q' {
                        origin + xy(&mut s)?
                    } else {
                        at * 2. - last_q.unwrap_or(at)
                    };
                    let end = origin + xy(&mut s)?;
                    path.cubic(at + (a - at) * (2. / 3.), end + (a - end) * (2. / 3.), end);
                    quad = Some(a);
                    end
                }
                b'A' => {
                    let r = xy(&mut s)?;
                    let angle = number(&mut s)?;
                    let large = flag(&mut s)?;
                    let sweep = flag(&mut s)?;
                    let end = origin + xy(&mut s)?;
                    let start = path.0.len();
                    arc(&mut path, at, end, r, angle, large, sweep);
                    skip.extend(start..path.0.len().saturating_sub(1));
                    end
                }
                _ => return None,
            };
            p.valid().then_some(p)
        };
        let Some(p) = segment() else {
            path.0.truncate(before);
            break;
        };
        at = p;
        closed = false;
    }
    (path, skip)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::Verb;
    #[test]
    fn syntax_and_transforms() {
        assert_eq!(list("1.5.5-3e2 3em 4", 20), [1.5, 0.5, -300., 3.]);
        assert_eq!(list(" 1, -2 +3,.5e1 1e999", 20), [1., -2., 3., 5.]);
        assert_eq!(points("0,0 10,0 10").len(), 2);
        assert_eq!(
            transform("translate(10) scale(2,3)"),
            Some(Matrix(2., 0., 0., 3., 10., 0.))
        );
        assert!(transform("scale(1 x)").is_none());
        let turned = transform("rotate(90 10 10)")
            .unwrap()
            .map(Point::new(20., 10.));
        assert!((turned - Point::new(10., 20.)).length() < 0.00001);
        assert!(data("L10 10").0.is_empty());
        assert_eq!(data("M0 0L1 2L 5").0.len(), 2);
        assert_eq!(data("M10 10l5 0z l1 1").0.len(), 5);
        assert!(matches!(data("m1 1 1 1").0[1],Verb::Line(p) if p==Point::new(2.,2.)));
        assert!(
            matches!(data("M0 0C0 10 10 10 10 0S20 -10 20 0").0[2],Verb::Cubic(p,..) if p==Point::new(10.,-10.))
        );
    }
    #[test]
    fn arcs() {
        let quarter = data("M10 0A10 10 0 0 1 0 10");
        assert_eq!(quarter.0.len(), 2);
        assert!(
            matches!(quarter.0[1],Verb::Cubic(a,b,_) if (a-Point::new(10.,5.52285)).length()<1e-3 && (b-Point::new(5.52285,10.)).length()<1e-3)
        );
        assert_eq!(data("M10 0A10 10 0 1 1 0 10").0.len(), 4);
        for (spec, dy) in [("M0 0a1 1 0 0110 0", -5.), ("M0 0a5 5 0 1010 0", 5.)] {
            let p = data(spec);
            assert_eq!(p.0.len(), 3);
            assert!(matches!(p.0[1],Verb::Cubic(_,_,p) if (p-Point::new(5.,dy)).length()<0.001));
            assert!(matches!(p.0[2],Verb::Cubic(_,_,p) if p==Point::new(10.,0.)));
        }
        assert_eq!(data("M0 0A0 5 0 0 1 10 0A1 1 0 0 1 10 0").0.len(), 2);
        assert!(
            matches!(data("M0 0a1 1 0 00.5.5").0.last(),Some(Verb::Cubic(_,_,p)) if *p==Point::new(0.5,0.5))
        );
    }
}
