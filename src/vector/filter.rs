//! A small, acyclic image-filter graph. Results are local to a bounded
//! layer. Unavailable inputs behave as transparent black.
mod blur;
mod relief;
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
    Morphology {
        radius: Point,
        dilate: bool,
    },
    Diffuse {
        surface: f32,
        constant: f32,
        light: [f32; 3],
        color: Pixel,
    },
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

// Offset reads a translated rectangle in the same colour space. Walk
// away from the overwritten rows so overlapping copies are safe even
// when the previous result is the only available working layer.
fn shift(pixels: &mut [Pixel], w: usize, dx: isize, dy: isize, stop: &dyn Fn() -> bool) -> bool {
    let h = pixels.len() / w;
    if dx == 0 && dy == 0 {
        return true;
    }
    let count = w.saturating_sub(dx.unsigned_abs());
    let from = (-dx).max(0) as usize;
    let to = dx.max(0) as usize;
    for row in 0..h {
        if stop() {
            return false;
        }
        let y = if dy > 0 { h - row - 1 } else { row };
        let at = y * w;
        if count > 0
            && let Some(src) = y.checked_add_signed(-dy).filter(|&i| i < h)
        {
            let start = src * w + from;
            pixels.copy_within(start..start + count, at + to);
            pixels[at..at + to].fill([0; 4]);
            pixels[at + to + count..at + w].fill([0; 4]);
        } else {
            pixels[at..at + w].fill([0; 4]);
        }
    }
    true
}

fn clip(data: &mut [Pixel], w: usize, r: Rect, stop: &dyn Fn() -> bool) -> bool {
    let h = data.len() / w;
    // Membership is tested at the pixel centre with an exclusive end.
    let edge = |v: f32, n: usize| (((v as f64 - 0.5).ceil()) as usize).min(n);
    let (left, right) = (edge(r.x, w), edge(r.right(), w));
    let (top, bottom) = (edge(r.y, h), edge(r.bottom(), h));
    if left == 0 && right == w && top == 0 && bottom == h {
        return true;
    }
    for (i, row) in data.chunks_exact_mut(w).enumerate() {
        if stop() {
            return false;
        }
        if i < top || i >= bottom || left >= right {
            row.fill([0; 4]);
        } else {
            row[..left].fill([0; 4]);
            row[right..].fill([0; 4]);
        }
    }
    true
}

fn scale(p: Point, m: Matrix) -> Point {
    Point::new(p.x * m.0.hypot(m.1), p.y * m.2.hypot(m.3))
}

// Include the unmodified input (possibly sampled at an offset) and
// every primitive's output. Each primitive is clipped before the next
// starts. Give box filters enough space for their intermediate passes,
// even when the centre of a shadow would lie outside its final bounds.
// The caller pads by one additional pixel for AA and Sobel neighbours.
pub(super) fn layer_bounds(filters: &[Filter], m: Matrix, source: Rect) -> Option<Rect> {
    let mut total = source;
    for f in filters {
        let mut area = f.region?.map(m);
        if let Primitive::Blur(r) | Primitive::Shadow(_, r, _) = f.op {
            let r = scale(r, m);
            let reach = r.x.abs().max(r.y.abs()).min(512.).ceil();
            area = area.pad(3. * reach);
        }
        total = total.union(area);
    }
    Some(total)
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
    let mut alpha_only = [false; MAX_FILTERS];
    for (step, f) in filter.iter().enumerate() {
        let live = results.iter().filter(|r| !r.is_empty()).count();
        // Pointwise operations can consume their last input in place.
        // A shadow still needs the unmodified input after blurring.
        let recycle = if matches!(f.op, Primitive::Shadow(..)) {
            None
        } else {
            results
                .iter()
                .enumerate()
                .position(|(i, src)| !src.is_empty() && last_use[i] == step)
        };
        if (live >= capacity && recycle.is_none()) || !budget.spend(w * h) {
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
        // Offset, morphology and blur preserve the black RGB channels
        // of SourceAlpha even when a named result is reused later.
        let mask = match f.input {
            Source::Alpha | Source::Clear => true,
            Source::Graphic => false,
            Source::Result(i) => alpha_only.get(i).copied().unwrap_or(false),
        };
        alpha_only[step] = mask
            && matches!(
                f.op,
                Primitive::Blur(_) | Primitive::Morphology { .. } | Primitive::Offset(_)
            );
        let mut out = match recycle {
            Some(n) => std::mem::take(&mut results[n]),
            None => spare.take().unwrap_or_else(|| vec![[0; 4]; w * h]),
        };
        let input = |src: Source, i: usize, old: Pixel| {
            let p = match src {
                Source::Graphic => img.pixels[i],
                Source::Alpha => return [0, 0, 0, img.pixels[i][3]],
                Source::Clear => return [0; 4],
                Source::Result(n) if Some(n) == recycle => old,
                Source::Result(n) => results.get(n).map_or([0; 4], |r| r[i]),
            };
            if linear != working(src) {
                convert(p, linear)
            } else {
                p
            }
        };
        let from_rgb = |p| if linear { convert(p, true) } else { p };
        let (dx, dy) = match f.op {
            Primitive::Offset(p) | Primitive::Shadow(p, ..) => {
                let d = m.map(p) - m.map(Point::default());
                let coord = |v: f32| v.round().clamp(-65536., 65536.) as isize;
                (coord(d.x), coord(d.y))
            }
            _ => (0, 0),
        };
        let offset = |i: usize| {
            let x = (i % w).checked_add_signed(-dx)?;
            let y = (i / w).checked_add_signed(-dy)?;
            (x < w && y < h).then(|| input(f.input, y * w + x, [0; 4]))
        };
        if let Primitive::Merge(s) = &f.op
            && !budget.spend((w * h).saturating_mul(s.len()))
        {
            return false;
        }
        match f.op {
            Primitive::Offset(_) if recycle.is_some() => {
                if !shift(&mut out, w, dx, dy, budget.stop) {
                    return false;
                }
            }
            Primitive::Blur(_) | Primitive::Morphology { .. } | Primitive::Diffuse { .. }
                if recycle.is_some() && (mask || linear == working(f.input)) => {}
            Primitive::Blur(_) | Primitive::Morphology { .. } | Primitive::Diffuse { .. }
                if f.input == Source::Graphic && !linear =>
            {
                out.copy_from_slice(&img.pixels)
            }
            Primitive::Flood(c) => out.fill(from_rgb(c)),
            _ => {
                for (i, dst) in out.iter_mut().enumerate() {
                    if i % 65536 == 0 && (budget.stop)() {
                        return false;
                    }
                    let old = *dst;
                    let src = input(f.input, i, old);
                    *dst = match &f.op {
                        Primitive::Blur(_)
                        | Primitive::Morphology { .. }
                        | Primitive::Diffuse { .. } => src,
                        Primitive::Offset(_) => offset(i).unwrap_or([0; 4]),
                        Primitive::Shadow(_, _, c) => {
                            let mut color = from_rgb(*c);
                            let a = offset(i).map_or(0, |p| p[3]);
                            color[3] = ((a as u16 * c[3] as u16 + 127) / 255) as u8;
                            color
                        }
                        Primitive::Flood(_) => unreachable!(),
                        Primitive::Blend(other, b) => {
                            let mut p = input(*other, i, old);
                            b.over(&mut p, src, 1.);
                            p
                        }
                        Primitive::Composite(other, op) => {
                            composite(src, input(*other, i, old), *op)
                        }
                        Primitive::Merge(nodes) => {
                            let mut p = [0; 4];
                            for &node in nodes {
                                Blend::Normal.over(&mut p, input(node, i, old), 1.)
                            }
                            p
                        }
                        Primitive::Matrix(table) => std::array::from_fn(|k| {
                            let row = &table[5 * k..];
                            (row[4] * 255. + (0..4).map(|j| row[j] * src[j] as f32).sum::<f32>())
                                .round() as u8
                        }),
                        Primitive::Transfer(table) => {
                            std::array::from_fn(|k| table[k][src[k] as usize])
                        }
                    }
                }
            }
        }
        if let Primitive::Blur(r) | Primitive::Shadow(_, r, _) = f.op {
            let alpha = alpha_only[step] || matches!(f.op, Primitive::Shadow(_, _, [0, 0, 0, _]));
            let radius = scale(r, m);
            let done = if alpha {
                blur::run::<true>(&mut out, w, h, radius, budget)
            } else {
                blur::run::<false>(&mut out, w, h, radius, budget)
            };
            if !done {
                return false;
            }
            if matches!(f.op, Primitive::Shadow(..)) {
                for (i, dst) in out.iter_mut().enumerate() {
                    if i % 65536 == 0 && (budget.stop)() {
                        return false;
                    }
                    Blend::Normal.over(dst, input(f.input, i, [0; 4]), 1.)
                }
            }
        }
        if let Primitive::Morphology { radius, dilate } = f.op
            && !relief::morphology(&mut out, w, scale(radius, m), dilate, mask, budget)
        {
            return false;
        }
        if let Primitive::Diffuse {
            surface,
            constant,
            light,
            color,
        } = f.op
            && !relief::diffuse(
                &mut out,
                w,
                surface,
                constant,
                light,
                from_rgb(color),
                budget,
            )
        {
            return false;
        }
        if let Some(region) = f.region
            && !clip(&mut out, w, region.map(m), budget.stop)
        {
            return false;
        }
        results.push(out);
        spaces.push(linear);
        if step + 1 < filter.len() {
            for (n, result) in results.iter_mut().enumerate() {
                if last_use[n] == step && !result.is_empty() {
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
    fn recycled_offsets_move_rows_in_both_directions_and_keep_named_inputs() {
        let (w, h) = (7, 11);
        let mut src = blank(w, h, [0; 4]);
        for (i, p) in src.pixels.iter_mut().enumerate() {
            *p = [i as u8, 129, 23, 187];
        }
        for dy in [-15, -3, 0, 4, 11] {
            for dx in [-7, -2, 0, 3, 19] {
                let graph = [
                    step(Source::Graphic, Primitive::Offset(Point::default())),
                    step(
                        Source::Result(0),
                        Primitive::Offset(Point::new(dx as f32, dy as f32)),
                    ),
                    step(
                        Source::Clear,
                        Primitive::Merge(vec![
                            Source::Result(1),
                            Source::Graphic,
                            Source::Result(1),
                        ]),
                    ),
                ];
                let mut result = src.clone();
                let mut fuel = 100000;
                assert!(apply(
                    &mut result,
                    &graph,
                    Matrix::ID,
                    w * h,
                    &mut Budget {
                        fuel: &mut fuel,
                        stop: &|| false
                    }
                ));
                for (i, p) in result.pixels.iter().enumerate() {
                    let x = (i % w) as i32 - dx;
                    let y = (i / w) as i32 - dy;
                    let moved = if x >= 0 && x < w as i32 && y >= 0 && y < h as i32 {
                        src.pixels[y as usize * w + x as usize]
                    } else {
                        [0; 4]
                    };
                    let mut want = moved;
                    Blend::Normal.over(&mut want, src.pixels[i], 1.);
                    Blend::Normal.over(&mut want, moved, 1.);
                    assert_eq!(*p, want, "({dx},{dy}) at {i}");
                }
            }
        }
    }

    #[test]
    fn rectangular_regions_clip_exactly_at_pixel_centres() {
        for x in [-1., 0.5f32.next_down(), 0.5, 0.5f32.next_up(), 1.25, 5.5] {
            let r = Rect::new(x, 0.5, 2., 3.);
            let mut pixels = [[255; 4]; 20];
            assert!(clip(&mut pixels, 5, r, &|| false));
            for (i, p) in pixels.iter().enumerate() {
                let pos = Point::new((i % 5) as f32 + 0.5, (i / 5) as f32 + 0.5);
                assert_eq!(*p, if r.contains(pos) { [255; 4] } else { [0; 4] });
            }
        }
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
        assert_eq!(run(&graph, 2), (true, red));
        assert_eq!(run(&graph, 1), (false, [1, 2, 3, 255]));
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
    fn blur_uses_one_result_and_failed_filters_preserve_the_original() {
        let mut graph = vec![step(Source::Graphic, Primitive::Blur(Point::new(1., 1.)))];
        assert_eq!(run(&graph, 0), (false, [1, 2, 3, 255]));
        assert!(run(&graph, 1).0);
        graph.push(step(
            Source::Result(0),
            Primitive::Shadow(Point::default(), Point::default(), [0; 4]),
        ));
        assert_eq!(run(&graph, 1), (false, [1, 2, 3, 255]));
        assert!(run(&graph, 2).0);
        let forward = [step(
            Source::Result(usize::MAX),
            Primitive::Offset(Point::default()),
        )];
        assert_eq!(run(&forward, 1), (true, [0; 4]));
    }
}
