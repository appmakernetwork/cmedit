//! A small, acyclic image-filter graph. Results are local to a bounded
//! layer. Unavailable inputs behave as transparent black.
use super::{Blend, Image, Matrix, Pixel, Point, Rect, raster::Budget};
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    Graphic,
    Alpha,
    Result(usize),
    Clear,
}
#[derive(Debug, Clone, Copy)]
pub enum Op {
    Over,
    In,
    Out,
    Atop,
    Xor,
    Plus,
    Arithmetic([f32; 4]),
}
#[derive(Debug, Clone)]
pub enum Primitive {
    Blur(Point),
    Offset(Point),
    Shadow(Point, Point, Pixel),
    Flood(Pixel),
    Matrix([f32; 20]),
    Blend(Source, Blend),
    Composite(Source, Op),
    Merge(Vec<Source>),
    Transfer(Box<[[u8; 256]; 4]>),
}
#[derive(Debug, Clone)]
pub struct Filter {
    pub input: Source,
    pub linear_rgb: bool,
    pub op: Primitive,
    pub region: Option<Rect>,
}

fn convert(mut p: Pixel, linear: bool) -> Pixel {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[[u8; 256]; 2]> = OnceLock::new();
    let tables = TABLE.get_or_init(|| {
        std::array::from_fn(|j| {
            std::array::from_fn(|i| {
                let x = i as f32 / 255.;
                let y = if j == 1 {
                    if x <= 0.04045 {
                        x / 12.92
                    } else {
                        ((x + 0.055) / 1.055).powf(2.4)
                    }
                } else if x <= 0.0031308 {
                    12.92 * x
                } else {
                    1.055 * x.powf(1. / 2.4) - 0.055
                };
                (y * 255.).round() as u8
            })
        })
    });
    for c in &mut p[..3] {
        *c = tables[usize::from(linear)][*c as usize]
    }
    p
}
fn composite(src: Pixel, dest: Pixel, op: Op) -> Pixel {
    let a = src[3] as f32 / 255.;
    let b = dest[3] as f32 / 255.;
    let (u, v) = match op {
        Op::Over => (1., 1. - a),
        Op::In => (b, 0.),
        Op::Out => (1. - b, 0.),
        Op::Atop => (b, 1. - a),
        Op::Xor => (1. - b, 1. - a),
        _ => (1., 1.),
    };
    let mix = |x: f32, y: f32| {
        match op {
            Op::Arithmetic([k, l, m, q]) => k * x * y + l * x + m * y + q,
            _ => x * u + y * v,
        }
        .clamp(0., 1.)
    };
    let alpha = mix(a, b);
    if alpha < 0.001 {
        return [0; 4];
    }
    let chan = |i: usize| {
        (255. * mix(a * src[i] as f32 / 255., b * dest[i] as f32 / 255.) / alpha).round() as u8
    };
    [chan(0), chan(1), chan(2), (alpha * 255.).round() as u8]
}

fn pass(
    src: &[Pixel],
    out: &mut [Pixel],
    w: usize,
    h: usize,
    horizontal: bool,
    r: usize,
    budget: &mut Budget<'_>,
) -> bool {
    let (size, n, step, skip) = if horizontal {
        (w, h, 1, w)
    } else {
        (h, w, w, 1)
    };
    let update = |s: &mut [i64; 4], p: Pixel, sign: i64| {
        let a = p[3] as i64 * sign;
        for k in 0..3 {
            s[k] += p[k] as i64 * a
        }
        s[3] += a;
    };
    for j in 0..n {
        if !budget.spend(3 * size) {
            return false;
        }
        let first = j * skip;
        let mut sum = [0i64; 4];
        for i in 0..size.min(r) {
            update(&mut sum, src[first + i * step], 1)
        }
        for x in 0..size {
            if x + r < size {
                update(&mut sum, src[first + (x + r) * step], 1)
            }
            if x > r {
                update(&mut sum, src[first + (x - r - 1) * step], -1)
            }
            let a = sum[3];
            let chan = |i: usize| ((sum[i] + a / 2) / a.max(1)) as u8;
            out[first + x * step] = [
                chan(0),
                chan(1),
                chan(2),
                ((a + r as i64) / (2 * r + 1) as i64) as u8,
            ];
        }
    }
    true
}
fn blur(data: &mut Vec<Pixel>, w: usize, h: usize, radius: Point, budget: &mut Budget<'_>) -> bool {
    let mut tmp = vec![[0; 4]; data.len()];
    // Three sliding windows approximate a Gaussian in linear time.
    for (horizontal, sigma) in [(true, radius.x), (false, radius.y)] {
        let sigma = sigma.abs().min(512.);
        let r = ((4. * sigma * sigma + 1.).sqrt() - 1.) * 0.5;
        let low = r.floor();
        let n = (3. * (sigma * sigma - low * (low + 1.)) / (2. * (low + 1.))).round() as usize;
        for k in 0..3 {
            let radius = low as usize + usize::from(k < n);
            if radius == 0 {
                continue;
            }
            if !pass(data, &mut tmp, w, h, horizontal, radius, budget) {
                return false;
            }
            std::mem::swap(data, &mut tmp);
        }
    }
    true
}
pub(super) fn apply(
    img: &mut Image,
    filter: &[Filter],
    m: Matrix,
    room: usize,
    budget: &mut Budget<'_>,
) -> bool {
    let (w, h) = (img.width, img.height);
    const MAX_FILTERS: usize = 32;
    if filter.len() > MAX_FILTERS || w == 0 || h == 0 {
        return false;
    }
    // An Inkscape effect can contain many steps but only two or three
    // live images. Keep each named result until its last consumer, then
    // reuse its storage. Forward and invalid references stay transparent.
    let mut last_use: [usize; MAX_FILTERS] = std::array::from_fn(|i| i);
    for (i, f) in filter.iter().enumerate() {
        let mut mark = |source| {
            if let Source::Result(n) = source
                && n < i
            {
                last_use[n] = i;
            }
        };
        mark(f.input);
        match &f.op {
            Primitive::Blend(src, _) | Primitive::Composite(src, _) => mark(*src),
            Primitive::Merge(nodes) => nodes.iter().copied().for_each(mark),
            _ => {}
        }
    }
    let capacity = room / (w * h);
    let mut spare = None;
    let mut results: Vec<Vec<Pixel>> = vec![];
    let mut spaces = Vec::new();
    let scale = |q: Point| Point::new(q.x * m.0.hypot(m.1), q.y * m.2.hypot(m.3));
    for (step, f) in filter.iter().enumerate() {
        let live = results.iter().filter(|r| !r.is_empty()).count();
        let scratch = usize::from(matches!(f.op, Primitive::Blur(_) | Primitive::Shadow(..)));
        if live + 1 + scratch > capacity || !budget.spend(w * h) {
            return false;
        }
        let working = |src: Source| match src {
            Source::Result(n) => spaces.get(n).copied().unwrap_or(false),
            _ => false,
        };
        let linear = if matches!(f.op, Primitive::Offset(_)) {
            working(f.input)
        } else {
            f.linear_rgb
        };
        let input = |src: Source, i: usize| {
            let p = match src {
                Source::Graphic => img.pixels[i],
                Source::Alpha => return [0, 0, 0, img.pixels[i][3]],
                Source::Clear => return [0; 4],
                Source::Result(n) => results.get(n).map_or([0; 4], |r| r[i]),
            };
            if linear != working(src) {
                convert(p, linear)
            } else {
                p
            }
        };
        let from_rgb = |p| if linear { convert(p, true) } else { p };
        let mut out = spare.take().unwrap_or_else(|| vec![[0; 4]; w * h]);
        let first = |i| input(f.input, i);
        let offset = |pt: Point, i: usize| {
            let delta = m.map(pt) - m.map(Point::default());
            let x =
                (i % w).checked_add_signed(-(delta.x.round().clamp(-65536., 65536.) as isize))?;
            let y =
                (i / w).checked_add_signed(-(delta.y.round().clamp(-65536., 65536.) as isize))?;
            (x < w && y < h).then(|| first(y * w + x))
        };
        if let Primitive::Merge(s) = &f.op
            && !budget.spend(w * h * s.len())
        {
            return false;
        }
        for (i, dst) in out.iter_mut().enumerate() {
            if i % 65536 == 0 && (budget.stop)() {
                return false;
            }
            let src = first(i);
            *dst = match &f.op {
                Primitive::Blur(_) => src,
                Primitive::Offset(d) => offset(*d, i).unwrap_or([0; 4]),
                Primitive::Shadow(d, _, c) => {
                    let mut color = from_rgb(*c);
                    let a = offset(*d, i).map_or(0, |p| p[3]);
                    color[3] = ((a as u16 * c[3] as u16 + 127) / 255) as u8;
                    color
                }
                Primitive::Flood(c) => from_rgb(*c),
                Primitive::Blend(other, b) => {
                    let mut p = input(*other, i);
                    b.over(&mut p, src, 1.);
                    p
                }
                Primitive::Composite(other, op) => composite(src, input(*other, i), *op),
                Primitive::Merge(nodes) => {
                    let mut p = [0; 4];
                    for &node in nodes {
                        Blend::Normal.over(&mut p, input(node, i), 1.)
                    }
                    p
                }
                Primitive::Matrix(table) => std::array::from_fn(|k| {
                    let row = &table[5 * k..];
                    (row[4] * 255. + (0..4).map(|j| row[j] * src[j] as f32).sum::<f32>()).round()
                        as u8
                }),
                Primitive::Transfer(table) => std::array::from_fn(|k| table[k][src[k] as usize]),
            }
        }
        if let Primitive::Blur(r) | Primitive::Shadow(_, r, _) = f.op {
            if !blur(&mut out, w, h, scale(r), budget) {
                return false;
            }
            if matches!(f.op, Primitive::Shadow(..)) {
                for (i, dst) in out.iter_mut().enumerate() {
                    Blend::Normal.over(dst, first(i), 1.)
                }
            }
        }
        if let Some(region) = f.region {
            let rect = region.map(m);
            for (i, dst) in out.iter_mut().enumerate() {
                if !rect.contains(Point::new((i % w) as f32 + 0.5, (i / w) as f32 + 0.5)) {
                    *dst = [0; 4]
                }
            }
        }
        results.push(out);
        spaces.push(linear);
        if step + 1 < filter.len() {
            for (n, result) in results.iter_mut().enumerate() {
                if last_use[n] == step {
                    spare = Some(std::mem::take(result));
                }
            }
        }
    }
    if let Some(mut last) = results.pop() {
        if spaces.last() == Some(&true) {
            for p in &mut last {
                *p = convert(*p, false)
            }
        }
        img.pixels = last
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::raster::blank;

    fn step(input: Source, op: Primitive) -> Filter {
        Filter {
            input,
            op,
            linear_rgb: false,
            region: None,
        }
    }

    fn run(graph: &[Filter], slots: usize) -> (bool, Pixel) {
        let mut img = blank(4, 4, [1, 2, 3, 255]);
        let mut budget = Budget {
            stop: &|| false,
            fuel: &mut 1_000_000,
        };
        let ok = apply(&mut img, graph, Matrix::ID, 16 * slots, &mut budget);
        (ok, img.pixels[0])
    }

    #[test]
    fn long_chains_reuse_dead_results_and_preserve_named_inputs() {
        let red = [255, 0, 0, 255];
        let mut graph = vec![
            step(Source::Graphic, Primitive::Flood(red)),
            step(Source::Graphic, Primitive::Flood([0, 0, 255, 255])),
        ];
        for i in 2..30 {
            graph.push(step(
                Source::Result(i - 1),
                Primitive::Offset(Point::default()),
            ));
        }
        graph.push(step(
            Source::Clear,
            Primitive::Merge(vec![Source::Result(29), Source::Result(0)]),
        ));
        assert_eq!(run(&graph, 3), (true, red));
        assert_eq!(run(&graph, 2), (false, [1, 2, 3, 255]));
        graph[30] = step(
            Source::Result(29),
            Primitive::Composite(Source::Result(0), Op::Out),
        );
        assert_eq!(run(&graph, 3), (true, [0; 4]));
        graph[30] = step(
            Source::Clear,
            Primitive::Blend(Source::Result(0), Blend::Normal),
        );
        assert_eq!(run(&graph, 3), (true, red));
    }

    #[test]
    fn blur_reserves_scratch_and_failed_filters_preserve_the_original() {
        let mut graph = vec![step(Source::Graphic, Primitive::Blur(Point::new(1., 1.)))];
        assert_eq!(run(&graph, 1), (false, [1, 2, 3, 255]));
        assert!(run(&graph, 2).0);
        graph.push(step(
            Source::Result(0),
            Primitive::Shadow(Point::default(), Point::default(), [0; 4]),
        ));
        assert_eq!(run(&graph, 2), (false, [1, 2, 3, 255]));
        assert!(run(&graph, 3).0);
        let forward = [step(
            Source::Result(usize::MAX),
            Primitive::Offset(Point::default()),
        )];
        assert_eq!(run(&forward, 1), (true, [0; 4]));
    }
}
