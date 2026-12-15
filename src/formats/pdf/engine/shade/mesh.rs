use super::*;
type Vertex<C> = (Point, C);
struct Mesh<'a> {
    data: &'a [u8],
    offset: usize,
    flags: usize,
    coord: usize,
    component: usize,
    channels: usize,
    decode: Vec<f32>,
    work: usize,
    stop: &'a dyn Fn() -> bool,
}
fn tri<C>(out: &mut Vec<Triangle<C>>, a: Vertex<C>, b: Vertex<C>, c: Vertex<C>) {
    out.push(Triangle {
        points: [a.0, b.0, c.0],
        colors: [a.1, b.1, c.1],
    })
}
fn quad<C: Copy>(
    out: &mut Vec<Triangle<C>>,
    a: Vertex<C>,
    b: Vertex<C>,
    c: Vertex<C>,
    d: Vertex<C>,
) {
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
    fn components(&mut self) -> Option<[f32; 16]> {
        let mut v = [0.; 16];
        for (i, c) in v.iter_mut().enumerate().take(self.channels) {
            *c = self.sample(self.component, i + 2)?
        }
        Some(v)
    }
    fn vertex<C>(&mut self, paint: &impl Fn(&[f32]) -> C) -> Option<(u32, Vertex<C>)> {
        if self.work.is_multiple_of(256) && (self.stop)() {
            return None;
        }
        let flag = self.read(self.flags)?;
        let p = self.point()?;
        let c = paint(&self.components()?);
        self.work += 1;
        self.offset = self.offset.next_multiple_of(8);
        Some((flag, (p, c)))
    }
    fn free<C: Copy>(
        &mut self,
        paint: &impl Fn(&[f32]) -> C,
        out: &mut Vec<Triangle<C>>,
        cap: usize,
    ) {
        let mut old = None;
        for _ in 0..cap {
            let Some((flag, v)) = self.vertex(paint) else {
                break;
            };
            let (a, b, c) = match (flag, old) {
                (0, _) => {
                    let (Some((_, b)), Some((_, c))) = (self.vertex(paint), self.vertex(paint))
                    else {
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
    fn lattice<C: Copy>(
        &mut self,
        paint: &impl Fn(&[f32]) -> C,
        out: &mut Vec<Triangle<C>>,
        width: usize,
        cap: usize,
    ) {
        if !(2..=4096).contains(&width) || 2 * (width - 1) > cap {
            return;
        }
        let mut old = vec![];
        for _ in 0..1 + cap / (2 * (width - 1)) {
            let row: Vec<_> = (0..width)
                .map_while(|_| self.vertex(paint).map(|p| p.1))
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
    fn patches<C: Copy>(
        &mut self,
        paint: &impl Fn(&[f32]) -> C,
        out: &mut Vec<Triangle<C>>,
        tensor: bool,
        cap: usize,
    ) {
        let n = if tensor { 16 } else { 12 };
        let mut old = [Point::default(); 16];
        let mut colors = [[0.; 16]; 4];
        // Even a shared-edge patch consumes this many bits. Bound the
        // subdivision count without retaining another list of patches.
        let patches = (self.data.len() * 8
            / (self.flags + 2 * (n - 4) * self.coord + 2 * self.channels * self.component))
            .max(1);
        let max_side = ((cap as f32 / (patches * 2) as f32).sqrt() as usize).clamp(1, 12);
        while out.len() + 2 <= cap && !(self.stop)() {
            let Some(flag) = self.read(self.flags).map(|v| v as usize) else {
                break;
            };
            if flag > 3 || flag > 0 && out.is_empty() {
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
                let Some(color) = self.components() else {
                    return;
                };
                *v = color
            }
            self.offset = self.offset.next_multiple_of(8);
            old = p;
            if !tensor {
                coons(&mut p);
            }
            let Some(bounds) = Rect::points(p) else {
                return;
            };
            let side = ((bounds.w.max(bounds.h) / 24.).ceil() as usize).clamp(1, max_side);
            if out.len() + 2 * side * side > cap {
                break;
            }
            self.work += (side + 1) * (side + 1);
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
                let a = cubic([11, 12, 13, 4], v);
                let b = cubic([10, 15, 14, 5], v);
                let s = 1. - u;
                let point = left * (s * s * s)
                    + a * (3. * s * s * u)
                    + b * (3. * s * u * u)
                    + right * (u * u * u);
                // Interpolate in the PDF colour space, which need not
                // be linear in RGB (e.g. Lab, Indexed or a spot colour).
                let mut components = [0.; 16];
                for (k, component) in components.iter_mut().enumerate().take(self.channels) {
                    let mix = |i: usize, j: usize| colors[i][k] * (1. - v) + colors[j][k] * v;
                    *component = mix(0, 1) * (1. - u) + mix(3, 2) * u;
                }
                let c = paint(&components);
                (point, c)
            };
            let mut prev = vec![];
            for y in 0..=side {
                let row: Vec<_> = (0..=side)
                    .map(|x| sample(y as f32 / side as f32, x as f32 / side as f32))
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
    fn triangles<C: Copy>(
        &mut self,
        kind: usize,
        width: usize,
        cap: usize,
        paint: impl Fn(&[f32]) -> C,
    ) -> Vec<Triangle<C>> {
        let mut out = Vec::new();
        match kind {
            4 => self.free(&paint, &mut out, cap),
            5 => self.lattice(&paint, &mut out, width, cap),
            _ => self.patches(&paint, &mut out, kind == 7, cap),
        }
        out
    }
}

// Convert a Coons boundary to a bicubic tensor. Rotate the same
// stencil around the four corners in PDF perimeter order.
fn coons(p: &mut [Point; 16]) {
    for i in 0..4 {
        let at = |k: usize| p[(3 * i + k) % 12];
        p[12 + i] = ((at(1) + at(11)) * 6. + (at(4) + at(8)) * 3.
            - at(0) * 4.
            - (at(3) + at(9)) * 2.
            - at(6))
            * (1. / 9.);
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
        if !matches!(coord, 1 | 2 | 4 | 8 | 12 | 16 | 24 | 32)
            || !matches!(component, 1 | 2 | 4 | 8 | 12 | 16)
            || (kind != 5 && !matches!(flags, 2 | 4 | 8))
        {
            return None;
        }
        let width = if kind == 5 {
            get("VerticesPerRow").int()?
        } else {
            0
        };
        let channels = if func.is_some() { 1 } else { space.channels() };
        if !(1..=16).contains(&channels)
            || func.is_none() && !matches!(get("Function"), Value::Null)
        {
            return None;
        }
        let decode = get("Decode")
            .array()
            .get(..4 + 2 * channels)?
            .iter()
            .map(Value::num)
            .collect::<Option<Vec<_>>>()?;
        let data = file.stream(source.id()?, &mut self.streams).ok()?;
        let cost = if func.is_some() {
            1
        } else {
            space.cost().max(1)
        };
        let mut mesh = Mesh {
            data: &data,
            offset: 0,
            flags,
            coord,
            component,
            channels,
            decode,
            work: 0,
            stop: self.stop,
        };
        // A nonlinear function must be applied after interpolating the
        // parameter. Bound its cost independently of the number of pixels.
        let ramp = if let Some(func) = func {
            let (a, b) = (mesh.decode[4], mesh.decode[5]);
            self.tokens = self
                .tokens
                .checked_sub(256 * (space.cost() + func.cost()))?;
            let mut colors = [[0; 4]; 256];
            for (i, c) in colors.iter_mut().enumerate() {
                if i % 16 == 0 && (self.stop)() {
                    return None;
                }
                *c = space.pixel(&func.eval(&[a + (b - a) * (i as f32 / 255.)]));
            }
            Some((a, b, Arc::new(colors)))
        } else {
            None
        };
        let cap = (self.points / 3).min(40000).min(self.tokens / (cost * 3));
        let (op, len) = if let Some((a, b, ramp)) = ramp {
            let out = mesh.triangles(kind, width, cap, |v| {
                if a == b { 0. } else { (v[0] - a) / (b - a) }
            });
            let len = out.len();
            (Kind::RampMesh(out.into(), ramp), len)
        } else {
            let out = mesh.triangles(kind, width, cap, |v| space.pixel(v));
            let len = out.len();
            (Kind::Mesh(out.into()), len)
        };
        self.points = self.points.saturating_sub(len * 3);
        self.tokens = self.tokens.saturating_sub(mesh.work.max(len * 3) * cost);
        if len >= cap {
            self.warn("PDF mesh truncated")
        }
        (len > 0).then(|| Node::new(op))
    }
}
