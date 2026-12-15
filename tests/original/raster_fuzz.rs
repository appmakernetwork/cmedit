//! RasterSpec's 160 deterministic scenes. Advance the random stream for
//! unused controls as well, so the following commands keep the same seed.
use super::*;
#[derive(Clone, Copy)]
struct Gen(u64);
impl Gen {
    fn next(&mut self) -> u64 {
        let x = self.0
            ^ self
                .0
                .wrapping_mul(0x2545f4914f6cdd1d)
                .wrapping_add(0x9e3779b97f4a7c15);
        let y = x ^ (x >> 29);
        self.0 = y
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        y
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.next() >> 33) as usize % n
    }
    fn scalar(&mut self) -> f32 {
        let special = [
            0.,
            1.,
            -1.,
            0.5,
            63.9,
            1e-9,
            -1e-9,
            1e12,
            -1e12,
            1e300,
            -1e300,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            3.7,
            40.,
            1e6,
            -2.5,
        ];
        match special.get(self.pick(40)) {
            Some(&v) => v as f32,
            None => ((self.next() >> 40) as f64 / 65536. * 80. - 8.) as f32,
        }
    }
    fn point(&mut self) -> Point {
        Point::new(self.scalar(), self.scalar())
    }
    fn transform(&mut self) -> Matrix {
        match self.pick(6) {
            0 => Matrix::ID,
            1 => Matrix(self.scalar(), 0., 0., self.scalar(), 3., 4.),
            2 => Matrix(0., 0., 0., 0., 5., 5.),
            3 => Matrix::rotate(self.scalar()),
            4 => Matrix(self.scalar(), self.scalar(), self.scalar(), 1., 0., 0.),
            _ => Matrix(0.5, 0.2, -0.3, 1.5, 10., -4.),
        }
    }
    fn path(&mut self, n: usize) -> Path {
        let mut path = Path::default();
        let mut begin = Point::default();
        let mut current = begin;
        for _ in 0..n {
            let k = self.pick(6);
            let (p, q, r) = (self.point(), self.point(), self.point());
            current = match k {
                0 => {
                    path.mov(p);
                    begin = p;
                    p
                }
                2 => {
                    path.cubic(current.lerp(p, 2. / 3.), q.lerp(p, 2. / 3.), q);
                    q
                }
                3 => {
                    path.cubic(p, q, r);
                    r
                }
                4 => {
                    path.close();
                    begin
                }
                _ => {
                    path.line(p);
                    p
                }
            }
        }
        path
    }
    fn brush(&mut self, depth: usize) -> Brush {
        let k = self.pick(7);
        let transform = self.transform();
        let p = self.point();
        let q = self.point();
        let d = self.scalar();
        let spread = [
            Spread::Pad,
            Spread::Reflect,
            Spread::Repeat,
            Spread::None,
            Spread::PadStart,
            Spread::PadEnd,
        ][self.pick(6)];
        let gradient = |kind| {
            Brush::Gradient(Arc::new(Gradient {
                kind,
                spread,
                transform,
                stops: [(0., RED), (d, [0, 255, 0, 128]), (1., BLUE)].into(),
            }))
        };
        match k {
            0 => [51, 102, 153, 178].into(),
            1 => gradient(GradientKind::Linear(p, q)),
            2 => gradient(GradientKind::Radial {
                focal: p,
                inner: d,
                center: q,
                radius: 10.,
            }),
            3 => gradient(GradientKind::Radial {
                focal: p,
                inner: 0.,
                center: p,
                radius: d,
            }),
            4 => Brush::Sampled(tiny(), transform),
            5 if depth < 2 => Brush::Pattern {
                transform,
                tile: Rect::new(0., 0., d, 7.),
                items: self.commands(2, depth + 1).into(),
            },
            _ => BLACK.into(),
        }
    }
    fn commands(&mut self, n: usize, depth: usize) -> Vec<Node> {
        (0..n).map(|_| self.item(depth)).collect()
    }
    fn item(&mut self, depth: usize) -> Node {
        let k = self.pick(12);
        let m = self.transform();
        let n = self.pick(8);
        let path = self.path(n);
        let paint = self.brush(depth);
        let w = self.scalar();
        let d = self.pick(4);
        let dash: Arc<[f32]> = match d {
            0 => [].into(),
            1 => [0., 3.].into(),
            2 => [w, 2., 0.5].into(),
            _ => [-1., 2.].into(),
        };
        let s = Pen {
            width: w,
            cap: [Cap::Butt, Cap::Round, Cap::Square][d % 3],
            join: [Join::Miter, Join::Round, Join::Bevel][n % 3],
            miter: w,
            dash,
            offset: w,
            adjust: n % 2 == 1,
            fixed: false,
        };
        let b = (*self).pick(16);
        let p = Point::new;
        match k {
            0 | 1 => Node::new(Kind::Fill(
                path.into(),
                paint,
                if k == 0 { Rule::Nonzero } else { Rule::EvenOdd },
            ))
            .at(m),
            2 => Node::new(Kind::Stroke(path.into(), paint, s.into())).at(m),
            3 => Node::group([
                Node::fill(path.clone(), paint.clone())
                    .glyph(font::bundled("fine"), 1)
                    .at(m),
                Node::fill(path, paint),
            ])
            .at(m),
            4 => {
                let data = if n % 2 == 1 {
                    tiny()
                } else {
                    Arc::new(raster::blank(0, 0, CLEAR))
                };
                Node::new(Kind::Image(data, false)).at(m).alpha(w)
            }
            5 => {
                let stencil = bitmap(2, 2, |x, y| [0, 0, 0, [0, 255, 128, 7][x + 2 * y]]);
                mask(
                    Node::fill(full(1.), paint),
                    picture(stencil, 1., 1., true),
                    false,
                )
                .at(m)
            }
            6 => mesh([
                Triangle {
                    points: [p(0., 0.), p(w, 3.), p(4., w)],
                    colors: [RED, GREEN, BLUE],
                },
                Triangle {
                    points: [p(0., 0.); 3],
                    colors: [RED; 3],
                },
            ])
            .at(m),
            7 => Node::new(Kind::RampMesh(
                [Triangle {
                    points: [p(0., 0.), p(20., 1.), p(3., 20.)],
                    colors: [w, 0.5, -1.],
                }]
                .into(),
                Arc::new(std::array::from_fn(|i| [255 - i as u8, 0, i as u8, 255])),
            ))
            .at(m),
            8 if depth < 3 => clip(
                vec![fill(path.clone()).at(m), even(path)],
                Node::group(self.commands(3, depth + 1)),
            ),
            9 if depth < 3 => {
                let children = self.commands(3, depth + 1);
                let masks = self.commands(2, depth + 1);
                let filters = if d == 1 {
                    filter_ops(w, m, b % 2 == 1)
                } else {
                    vec![]
                };
                let mask = (n % 2 == 1).then(|| {
                    let invert = std::array::from_fn(|i| {
                        std::array::from_fn(|j| if i == 3 { 255 - j as u8 } else { j as u8 })
                    });
                    let cover = filtered(
                        masks,
                        vec![primitive(Primitive::Transfer(Box::new(invert)))],
                    );
                    (Arc::<[Node]>::from([cover]), true)
                });
                blended(
                    Node::new(Kind::Group(Group {
                        children: children.into(),
                        mask,
                        filters: filters.into(),
                        knockout: d == 2,
                        ..Default::default()
                    }))
                    .alpha(w.abs()),
                    BLENDS[b].0,
                )
            }
            10 if depth < 3 => Node::group(self.commands(3, depth + 1)).at(m),
            _ => fill(rect(1., 1., 5., 5.)).alpha(0.3),
        }
    }
}
fn tiny() -> Arc<Image> {
    bitmap(3, 2, |x, y| {
        std::array::from_fn(|c| ((4 * (x + 3 * y) + c) * 37) as u8)
    })
}
fn filter_ops(w: f32, m: Matrix, linear_rgb: bool) -> Vec<Filter> {
    use Primitive::{Blend as Mix, Blur, Composite, Flood, Merge, Offset, Shadow};
    let p = Point::new;
    let mut table = [0.; 20];
    table[..3].copy_from_slice(&[w, 1., 2.]);
    [
        Blur(p(w, 1.)),
        Offset(p(w, -2.)),
        Flood([26, 51, 76, 102]),
        Primitive::Matrix(table),
        Composite(Source::Alpha, Op::Xor),
        Composite(Source::Alpha, Op::Arithmetic([w, 1., 0.5, 0.])),
        Merge(vec![Source::Result(5), Source::Alpha]),
        Mix(Source::Alpha, Blend::Hue),
        Shadow(p(2., 3.), p(1., w), [0, 0, 0, 128]),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, op)| Filter {
        input: i.checked_sub(1).map_or(Source::Graphic, Source::Result),
        op,
        linear_rgb,
        region: Some(Rect::new(0., 0., w, 30.).map(m)),
    })
    .collect()
}
pub(super) fn run(t: &mut Checks) {
    let mut errors = vec![];
    for k in 1..=160 {
        let result = std::panic::catch_unwind(|| {
            let nodes = Gen(k * 7919 + 13).commands(6, 0);
            let output = render_limited(
                &scene(24, 20, nodes),
                24,
                20,
                Matrix(1.5, 0., 0.2, 1., 1., 2.),
                CLEAR,
                &|| false,
                200000,
            )
            .unwrap();
            let total = output
                .image
                .pixels
                .as_flattened()
                .iter()
                .map(|v| f64::from(*v))
                .sum::<f64>()
                + output.skipped as f64;
            total.is_finite()
        });
        if !matches!(result, Ok(true)) {
            errors.push(k);
        }
    }
    t.eq(4270, errors, vec![]);
}
