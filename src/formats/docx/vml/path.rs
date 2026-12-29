//! VML paths use coordinate pairs without separators between commands.
//! Limit both input tokens and expanded path verbs, including arcs.
use super::*;
use crate::vector::Verb;

pub(super) const VERBS: usize = 4096;

fn quadratic(path: &mut Path, from: Point, q: Point, end: Point) {
    path.cubic(
        from + (q - from) * (2. / 3.),
        end + (q - end) * (2. / 3.),
        end,
    );
}

fn numbers(s: &str, left: &mut usize) -> Vec<f32> {
    let mut rest = s;
    let mut out = vec![];
    while *left > 0 && !rest.is_empty() {
        rest = rest.trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace());
        let Some(&first) = rest.as_bytes().first() else {
            break;
        };
        let prefix = usize::from(matches!(first, b'-' | b'+' | b'@' | b'#'));
        let end = prefix
            + rest.as_bytes()[prefix..]
                .iter()
                .take_while(|&&c| c.is_ascii_digit() || c == b'.')
                .count();
        if end == 0 {
            rest = &rest[rest.chars().next().unwrap().len_utf8()..];
            continue;
        }
        *left -= 1;
        out.push(number(&rest[..end]).unwrap_or_default());
        rest = &rest[end..];
    }
    out
}

pub(super) fn custom(source: &str, space: Rect, target: Rect) -> (Path, bool, bool) {
    let mut path = Path::default();
    let mut pos = Point::default();
    let mut start = pos;
    let mut fill = true;
    let mut stroke = true;
    let mut s = source;
    let mut left = VERBS * 4;
    while left > 0 && path.0.len() < VERBS {
        let Some(at) = s.find(|c: char| c.is_ascii_alphabetic()) else {
            break;
        };
        s = &s[at..];
        let size = match s.get(..2) {
            Some("ae" | "al" | "at" | "ar" | "wa" | "wr" | "qb" | "qx" | "qy" | "nf" | "ns") => 2,
            _ => 1,
        };
        left -= 1;
        let command = &s[..size];
        s = &s[size..];
        let end = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
        let args = numbers(&s[..end], &mut left);
        s = &s[end..];
        let points = |p: &[f32]| Point::new(p[0], p[1]);
        match command {
            "m" | "t" | "l" | "r" | "qx" | "qy" => {
                for (i, p) in args.as_chunks::<2>().0.iter().enumerate() {
                    let to = if matches!(command, "t" | "r") {
                        pos + points(p)
                    } else {
                        points(p)
                    };
                    match command {
                        "m" | "t" if i == 0 => {
                            path.mov(to);
                            start = to
                        }
                        "qx" => quadratic(&mut path, pos, Point::new(to.x, pos.y), to),
                        "qy" => quadratic(&mut path, pos, Point::new(pos.x, to.y), to),
                        _ => path.line(to),
                    }
                    pos = to;
                }
            }
            "c" | "v" => {
                for p in args.as_chunks::<6>().0 {
                    let offset = if command == "v" {
                        pos
                    } else {
                        Point::default()
                    };
                    pos = offset + points(&p[4..]);
                    path.cubic(offset + points(p), offset + points(&p[2..]), pos);
                }
            }
            "qb" if args.len() >= 4 => {
                let closed = path.0.is_empty();
                let pts: Vec<_> = args.as_chunks::<2>().0.iter().map(|p| points(p)).collect();
                if closed {
                    start = pts[pts.len() - 1];
                    pos = start;
                    path.mov(start);
                }
                for (i, pair) in pts.windows(2).enumerate() {
                    let next = if i + 2 == pts.len() {
                        pair[1]
                    } else {
                        (pair[0] + pair[1]) * 0.5
                    };
                    quadratic(&mut path, pos, pair[0], next);
                    pos = next;
                }
                if closed {
                    path.close();
                }
            }
            "ae" | "al" | "at" | "ar" | "wa" | "wr" => {
                let angular = matches!(command, "ae" | "al");
                for (i, p) in args.chunks_exact(if angular { 6 } else { 8 }).enumerate() {
                    if path.0.len() >= VERBS {
                        break;
                    }
                    let (r, from, angle, sweep) = if angular {
                        let a = (-(p[4] as f64) / 65536.).to_radians();
                        let r = points(&p[2..]);
                        let from =
                            points(p) + Point::new(r.x * a.cos() as f32, r.y * a.sin() as f32);
                        (r, from, a, (-(p[5] as f64) / 65536.).to_radians())
                    } else {
                        let opposite = points(&p[2..]);
                        let c = (points(p) + opposite) * 0.5;
                        let from = points(&p[4..]);
                        let angle = |q: Point| ((q.y - c.y) as f64).atan2((q.x - c.x) as f64);
                        let a = angle(from);
                        let mut delta =
                            (angle(points(&p[6..])) - a).rem_euclid(std::f64::consts::TAU);
                        if command.starts_with('a') {
                            delta -= std::f64::consts::TAU;
                        }
                        (opposite - c, from, a, delta)
                    };
                    if (i == 0 && matches!(command, "al" | "ar" | "wr")) || path.0.is_empty() {
                        path.mov(from);
                        start = from;
                    } else {
                        path.line(from);
                    }
                    pos = geometry::arc(&mut path, from, r, angle, sweep);
                }
            }
            "nf" => fill = false,
            "ns" => stroke = false,
            "x" => {
                path.close();
                pos = start;
            }
            _ => (),
        }
    }
    path.0.truncate(VERBS);
    let m = space.fit(target, "none");
    let map = |p: &mut Point| {
        let q = m.map(*p);
        *p = Point::new(
            q.x.clamp(-64. * target.w, 64. * target.w),
            q.y.clamp(-64. * target.h, 64. * target.h),
        );
    };
    for v in &mut path.0 {
        match v {
            Verb::Move(p) | Verb::Line(p) => map(p),
            Verb::Cubic(a, b, c) => {
                map(a);
                map(b);
                map(c);
            }
            Verb::Close => (),
        }
    }
    (path, fill, stroke)
}
