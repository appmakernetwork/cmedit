use super::*;
type Vertex = (Point, Pixel);
struct Mesh<'a> {
    data: &'a [u8],
    offset: usize,
    flags: usize,
    coord: usize,
    component: usize,
    channels: usize,
    decode: Vec<f32>,
    space: Space,
    func: Option<Function>,
}
fn tri(out: &mut Vec<Triangle>, a: Vertex, b: Vertex, c: Vertex) {
    out.push(Triangle {
        points: [a.0, b.0, c.0],
        colors: [a.1, b.1, c.1],
    })
}
fn quad(out: &mut Vec<Triangle>, a: Vertex, b: Vertex, c: Vertex, d: Vertex) {
    tri(out, a, b, c);
    tri(out, b, d, c)
}
impl Mesh<'_> {
    fn read(&mut self, n: usize) -> Option<u32> {
        let mut x = 0;
        for i in self.offset..self.offset + n {
            x = (x << 1) + u32::from((*self.data.get(i / 8)? >> (7 - i % 8)) & 1)
        }
        self.offset += n;
        Some(x)
    }
    fn sample(&mut self, n: usize, index: usize) -> Option<f32> {
        let t = self.read(n)? as f32 / ((1u64 << n) - 1) as f32;
        let (&a, &b) = (self.decode.get(2 * index)?, self.decode.get(2 * index + 1)?);
        Some(a + t * (b - a))
    }
    fn point(&mut self) -> Option<Point> {
        Some(Point::new(
            self.sample(self.coord, 0)?,
            self.sample(self.coord, 1)?,
        ))
    }
    fn color(&mut self) -> Option<Pixel> {
        let mut v = [0.; 16];
        for (i, c) in v.iter_mut().enumerate().take(self.channels) {
            *c = self.sample(self.component, i + 2)?
        }
        Some(if let Some(func) = &self.func {
            self.space.pixel(&func.eval(&v[..self.channels]))
        } else {
            self.space.pixel(&v)
        })
    }
    fn vertex(&mut self) -> Option<(u32, Vertex)> {
        let flag = self.read(self.flags)?;
        let p = self.point()?;
        let c = self.color()?;
        self.offset = self.offset.next_multiple_of(8);
        Some((flag, (p, c)))
    }
    fn free(&mut self, out: &mut Vec<Triangle>, cap: usize) {
        let mut old = None;
        for _ in 0..cap {
            let Some((flag, v)) = self.vertex() else {
                break;
            };
            let (a, b, c) = match (flag, old) {
                (0, _) => {
                    let (Some((_, b)), Some((_, c))) = (self.vertex(), self.vertex()) else {
                        break;
                    };
                    (v, b, c)
                }
                (1, Some((_, b, c))) => (b, c, v),
                (2, Some((a, _, c))) => (a, c, v),
                _ => continue,
            };
            tri(out, a, b, c);
            old = Some((a, b, c));
        }
    }
    fn lattice(&mut self, out: &mut Vec<Triangle>, width: usize, cap: usize) {
        if !(2..=4096).contains(&width) {
            return;
        }
        let mut old = vec![];
        for _ in 0..1 + cap / (2 * (width - 1)) {
            let row: Vec<_> = (0..width)
                .map_while(|_| self.vertex().map(|p| p.1))
                .collect();
            if row.len() != width {
                break;
            }
            if !old.is_empty() {
                for i in 1..width {
                    quad(out, old[i - 1], old[i], row[i - 1], row[i])
                }
            }
            old = row;
        }
    }
    fn patches(&mut self, out: &mut Vec<Triangle>, tensor: bool, cap: usize) {
        let n = if tensor { 16 } else { 12 };
        let mut old = [Point::default(); 16];
        let mut colors = [[0; 4]; 4];
        let patches = (self.data.len() * 8
            / (self.flags + 2 * (n - 4) * self.coord + 2 * self.channels * self.component))
            .max(1);
        let side = ((cap as f32 / (patches * 2) as f32).sqrt() as usize).clamp(1, 20);
        while out.len() + 2 * side * side <= cap {
            let Some(flag) = self.read(self.flags).map(|v| v as usize) else {
                break;
            };
            if flag > 3 {
                break;
            }
            let mut p = [Point::default(); 16];
            let share = flag > 0;
            if share {
                for (i, x) in p[..4].iter_mut().enumerate() {
                    *x = old[(3 * flag + i) % 12]
                }
                colors[0] = colors[flag];
                colors[1] = colors[(flag + 1) % 4];
            }
            for v in &mut p[if share { 4 } else { 0 }..n] {
                let Some(point) = self.point() else { return };
                *v = point
            }
            for v in &mut colors[if share { 2 } else { 0 }..] {
                let Some(color) = self.color() else { return };
                *v = color
            }
            self.offset = self.offset.next_multiple_of(8);
            old = p;
            let sample = |u: f32, v: f32| {
                let cubic = |i: [usize; 4], t: f32| {
                    let s = 1. - t;
                    p[i[0]] * (s * s * s)
                        + p[i[1]] * (3. * s * s * t)
                        + p[i[2]] * (3. * s * t * t)
                        + p[i[3]] * (t * t * t)
                };
                let left = cubic([0, 1, 2, 3], v);
                let right = cubic([9, 8, 7, 6], v);
                let point = if tensor {
                    let a = cubic([11, 12, 13, 4], v);
                    let b = cubic([10, 15, 14, 5], v);
                    let s = 1. - u;
                    left * (s * s * s)
                        + a * (3. * s * s * u)
                        + b * (3. * s * u * u)
                        + right * (u * u * u)
                } else {
                    let top = cubic([0, 11, 10, 9], u);
                    let bottom = cubic([3, 4, 5, 6], u);
                    let corners = p[0].lerp(p[3], v).lerp(p[9].lerp(p[6], v), u);
                    left.lerp(right, u) + top.lerp(bottom, v) - corners
                };
                let c = std::array::from_fn(|k| {
                    let mix = |i: usize, j: usize| {
                        colors[i][k] as f32 * (1. - v) + colors[j][k] as f32 * v
                    };
                    (mix(0, 1) * (1. - u) + mix(3, 2) * u).round() as u8
                });
                (point, c)
            };
            let mut prev = vec![];
            for y in 0..=side {
                let row: Vec<_> = (0..=side)
                    .map(|x| sample(x as f32 / side as f32, y as f32 / side as f32))
                    .collect();
                if y > 0 {
                    for i in 1..=side {
                        quad(out, prev[i - 1], prev[i], row[i - 1], row[i])
                    }
                }
                prev = row;
            }
        }
    }
}
impl Engine<'_> {
    pub(super) fn mesh(&mut self, f: &Frame, source: &Value, kind: usize) -> Option<Node> {
        let file = self.file;
        let d = file.resolve(source);
        let get = |key| file.field(d, key);
        let space = Space::read(file, &f.resources, d.get("ColorSpace"), &mut self.streams);
        let func = Function::read(file, d.get("Function"), &mut self.streams);
        let (coord, component) = (
            get("BitsPerCoordinate").int()?,
            get("BitsPerComponent").int()?,
        );
        let flags = if kind == 5 {
            0
        } else {
            get("BitsPerFlag").int()?
        };
        if !(1..=32).contains(&coord) || !(1..=16).contains(&component) || flags > 8 {
            return None;
        }
        let data = file.stream(source.id()?, &mut self.streams).ok()?;
        let channels = if func.is_some() { 1 } else { space.channels() };
        let decode = get("Decode")
            .array()
            .iter()
            .take(36)
            .filter_map(Value::num)
            .collect();
        let cost = space.cost() + func.as_ref().map_or(0, Function::cost);
        let cap = (self.points / 3)
            .min(40000)
            .min(self.tokens / (cost * 3).max(1));
        let mut mesh = Mesh {
            data: &data,
            offset: 0,
            flags,
            coord,
            component,
            channels,
            decode,
            space,
            func,
        };
        let mut out = vec![];
        match kind {
            4 => mesh.free(&mut out, cap),
            5 => mesh.lattice(&mut out, get("VerticesPerRow").int()?, cap),
            _ => mesh.patches(&mut out, kind == 7, cap),
        }
        self.points = self.points.saturating_sub(out.len() * 3);
        self.tokens = self.tokens.saturating_sub(out.len() * 3 * cost);
        if out.len() >= cap {
            self.warn("PDF mesh truncated")
        }
        (!out.is_empty()).then(|| Node::new(Kind::Mesh(out.into())))
    }
}
