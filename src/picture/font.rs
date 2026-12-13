//! Small outline reader for the bundled, trusted CMeDit fonts only.
//! No dynamic font loading. Convert quadratic contours to short edges, then
//! integrate a non-zero winding fill over four subpixel scanlines.
use super::{Point, paint::Canvas};
type Edge = (Point, Point);

pub(crate) struct Font {
    glyf: &'static [u8],
    loca: &'static [u8],
    hmtx: &'static [u8],
    cmap: &'static [u8],
    kern: &'static [u8],
    metrics: usize,
    units: f32,
    wide: bool,
}
fn u(s: &[u8], i: usize) -> usize {
    u16::from_be_bytes([s[i], s[i + 1]]) as usize
}
fn i(s: &[u8], k: usize) -> i32 {
    u(s, k) as i16 as i32
}
fn big(s: &[u8], i: usize) -> usize {
    (u(s, i) << 16) + u(s, i + 2)
}
fn mid(a: Point, b: Point) -> Point {
    Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
}
impl Font {
    pub fn face(mono: bool, sans: bool) -> Self {
        let bytes: &'static [u8] = if sans {
            include_bytes!("../../assets/CMeDitSans-Regular.ttf")
        } else if mono {
            include_bytes!("../../assets/CMeDitMono-Regular.ttf")
        } else {
            include_bytes!("../../assets/CMeDitFine-Regular.ttf")
        };
        let table = |tag: &[u8; 4]| -> &'static [u8] {
            for n in 0..u(bytes, 4) {
                let p = 12 + 16 * n;
                if &bytes[p..p + 4] == tag {
                    return &bytes[big(bytes, p + 8)..][..big(bytes, p + 12)];
                }
            }
            &[]
        };
        let head = table(b"head");
        let cmap = table(b"cmap");
        let sub = (0..u(cmap, 2))
            .map(|n| &cmap[big(cmap, 8 + 8 * n)..])
            .find(|p| u(p, 0) == 4)
            .unwrap();
        Self {
            glyf: table(b"glyf"),
            loca: table(b"loca"),
            hmtx: table(b"hmtx"),
            cmap: sub,
            kern: table(b"kern"),
            metrics: u(table(b"hhea"), 34),
            units: u(head, 18) as f32,
            wide: u(head, 50) != 0,
        }
    }
    pub(crate) fn id(&self, c: char) -> usize {
        let code = c as usize;
        if code > 65535 {
            return 0;
        }
        let n = u(self.cmap, 6) / 2;
        let s = self.cmap;
        let (mut lo, mut hi) = (0, n);
        while lo < hi {
            let m = (lo + hi) / 2;
            if u(s, 14 + 2 * m) < code {
                lo = m + 1
            } else {
                hi = m
            }
        }
        if lo >= n {
            return 0;
        }
        let start = u(s, 16 + 2 * (n + lo));
        if code < start {
            return 0;
        }
        let delta = u(s, 16 + 2 * (2 * n + lo));
        let p = 16 + 2 * (3 * n + lo);
        let index = u(s, p);
        if index == 0 {
            return (code + delta) & 65535;
        }
        let g = u(s, p + index + 2 * (code - start));
        if g == 0 { 0 } else { (g + delta) & 65535 }
    }
    fn pair(&self, left: usize, right: usize) -> f32 {
        let data = self.kern;
        if data.len() < 18 || u(data, 8) >> 8 != 0 {
            return 0.;
        }
        let key = left << 16 | right;
        let (mut lo, mut hi) = (0, u(data, 10));
        while lo < hi {
            let m = (lo + hi) / 2;
            let off = 18 + m * 6;
            match big(data, off).cmp(&key) {
                std::cmp::Ordering::Less => lo = m + 1,
                std::cmp::Ordering::Greater => hi = m,
                std::cmp::Ordering::Equal => return i(data, off + 4) as f32,
            }
        }
        0.
    }
    fn outline(
        &self,
        id: usize,
        origin: Point,
        scale: f32,
        skew: f32,
        edges: &mut Vec<Edge>,
        depth: usize,
    ) {
        if depth > 5 || edges.len() > 16_384 {
            return;
        }
        let offset = |n: usize| {
            if self.wide {
                big(self.loca, 4 * n)
            } else {
                2 * u(self.loca, 2 * n)
            }
        };
        let g = &self.glyf[offset(id)..offset(id + 1)];
        if g.len() < 10 {
            return;
        }
        let contours = i(g, 0);
        if contours < 0 {
            let mut p = 10;
            loop {
                let flags = u(g, p);
                let id = u(g, p + 2);
                p += 4;
                let (x, y) = if flags & 1 != 0 {
                    p += 4;
                    (i(g, p - 4), i(g, p - 2))
                } else {
                    p += 2;
                    (g[p - 2] as i8 as i32, g[p - 1] as i8 as i32)
                };
                let mut sc = scale;
                if flags & 8 != 0 {
                    sc *= i(g, p) as f32 / 16384.;
                    p += 2
                } else if flags & 64 != 0 {
                    p += 4
                } else if flags & 128 != 0 {
                    p += 8
                }
                if flags & 2 != 0 {
                    self.outline(
                        id,
                        Point::new(
                            origin.x + (x as f32 + skew * y as f32) * scale,
                            origin.y - y as f32 * scale,
                        ),
                        sc,
                        skew,
                        edges,
                        depth + 1,
                    )
                }
                if flags & 32 == 0 {
                    break;
                }
            }
            return;
        }
        if contours == 0 {
            return;
        }
        let mut ends = vec![];
        for j in 0..contours as usize {
            ends.push(u(g, 10 + j * 2) + 1)
        }
        let n = *ends.last().unwrap();
        let mut p = 10 + ends.len() * 2;
        p += 2 + u(g, p);
        let mut flags = Vec::with_capacity(n);
        while flags.len() < n {
            let f = g[p];
            p += 1;
            let count = if f & 8 != 0 {
                p += 1;
                g[p - 1] as usize + 1
            } else {
                1
            };
            flags.extend(std::iter::repeat_n(f, count));
        }
        let mut axis = |short: u8, same: u8| {
            let mut value = 0;
            flags
                .iter()
                .map(|f| {
                    value += if f & short != 0 {
                        p += 1;
                        (g[p - 1] as i32) * if f & same != 0 { 1 } else { -1 }
                    } else if f & same != 0 {
                        0
                    } else {
                        p += 2;
                        i(g, p - 2)
                    };
                    value as f32 * scale
                })
                .collect::<Vec<_>>()
        };
        let xs = axis(2, 16);
        let ys = axis(4, 32);
        let point = |j: usize| Point::new(origin.x + xs[j] + skew * ys[j], origin.y - ys[j]);
        let mut a = 0;
        for b in ends {
            let start = if flags[a] & 1 != 0 {
                point(a)
            } else if flags[b - 1] & 1 != 0 {
                point(b - 1)
            } else {
                mid(point(a), point(b - 1))
            };
            let mut last = start;
            let mut control = None;
            let contour = flags[a..b]
                .iter()
                .enumerate()
                .map(|(j, f)| (point(a + j), f & 1 != 0));
            for (to, on) in contour.chain(std::iter::once((start, true))) {
                if let Some(q) = control {
                    let endpoint = if on { to } else { mid(q, to) };
                    let steps = ((last.distance(q) + q.distance(endpoint)) * 0.25)
                        .ceil()
                        .clamp(2., 24.) as usize;
                    let initial = last;
                    for k in 1..=steps {
                        let t = k as f32 / steps as f32;
                        let end = initial.lerp(q, t).lerp(q.lerp(endpoint, t), t);
                        edges.push((last, end));
                        last = end
                    }
                } else if on {
                    edges.push((last, to));
                    last = to
                }
                control = (!on).then_some(to)
            }
            a = b
        }
    }
    /// A baseline-relative outline, in ems. The drawing backend and the
    /// document readers deliberately use identical glyph metrics.
    pub(crate) fn vector_path(&self, c: char) -> crate::vector::Path {
        let mut p = crate::vector::Path::default();
        if c.is_whitespace() {
            return p;
        }
        let mut edges = vec![];
        self.outline(
            self.id(c),
            Point::default(),
            96. / self.units,
            0.,
            &mut edges,
            0,
        );
        let mut end = None;
        for (a, b) in edges {
            if end != Some(a) {
                if end.is_some() {
                    p.close()
                }
                p.mov(a * (1. / 96.));
            }
            if a != b {
                p.line(b * (1. / 96.))
            }
            end = Some(b);
        }
        if end.is_some() {
            p.close()
        }
        p
    }
    pub fn advance(&self, previous: Option<char>, c: char, size: f32, kern: bool) -> (f32, f32) {
        let id = self.id(c);
        let k = if kern {
            previous.map_or(0., |p| self.pair(self.id(p), id))
        } else {
            0.
        };
        let scale = size / self.units;
        (
            k * scale,
            u(self.hmtx, 4 * id.min(self.metrics - 1)) as f32 * scale,
        )
    }
    pub fn glyph(
        &self,
        canvas: &mut Canvas<'_>,
        at: Point,
        c: char,
        size: f32,
        italic: bool,
        color: [u8; 4],
    ) {
        if c.is_whitespace() {
            return;
        }
        let mut edges = vec![];
        self.outline(
            self.id(c),
            at,
            size / self.units,
            if italic { 0.18 } else { 0. },
            &mut edges,
            0,
        );
        if edges.is_empty() {
            return;
        }
        let mut crossings = Vec::new();
        let top = edges
            .iter()
            .map(|e| e.0.y.floor() as i32)
            .min()
            .unwrap()
            .max(0);
        let bottom = edges
            .iter()
            .map(|e| e.0.y.ceil() as i32)
            .max()
            .unwrap()
            .min(canvas.h as i32);
        if top >= bottom {
            return;
        }
        let left = edges
            .iter()
            .map(|e| e.0.x.floor() as i32)
            .min()
            .unwrap()
            .max(0);
        let right = edges
            .iter()
            .map(|e| e.0.x.ceil() as i32)
            .max()
            .unwrap()
            .min(canvas.w as i32);
        if left >= right {
            return;
        }
        let mut coverage = vec![0.; (right - left) as usize];
        for y in top..bottom {
            coverage.fill(0.);
            for step in 0..4 {
                let yy = y as f32 + (step as f32 + 0.5) * 0.25;
                crossings.clear();
                for &(a, b) in &edges {
                    if (a.y <= yy) != (b.y <= yy) {
                        crossings.push((
                            a.x + (yy - a.y) * (b.x - a.x) / (b.y - a.y),
                            if a.y < b.y { 1 } else { -1 },
                        ))
                    }
                }
                crossings.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                let (mut winding, mut start) = (0, 0f32);
                for &(x, d) in &crossings {
                    if winding == 0 {
                        start = x
                    }
                    winding += d;
                    if winding == 0 {
                        for j in (start.floor() as i32).max(left)..(x.ceil() as i32).min(right) {
                            coverage[(j - left) as usize] +=
                                ((j as f32 + 1.).min(x) - (j as f32).max(start)) * 0.25
                        }
                    }
                }
            }
            for (i, &v) in coverage.iter().enumerate() {
                if v > 0. {
                    canvas.dot(left + i as i32, y, color, v)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_fonts_have_valid_contours_and_metrics() {
        for (mono, sans) in [(true, false), (false, false), (false, true)] {
            let f = Font::face(mono, sans);
            let mut seen = std::collections::HashSet::new();
            let mut edges = vec![];
            for c in ('\0'..='\u{ffff}').chain(['🦀']) {
                let id = f.id(c);
                if !seen.insert(id) {
                    continue;
                }
                edges.clear();
                let (offset, w) = f.advance(Some('A'), c, 18., true);
                assert!(w.is_finite() && offset.is_finite());
                f.outline(id, Point::default(), 18. / f.units, 0.12, &mut edges, 0);
                assert!(edges.iter().all(|(a, b)| a.distance(*b).is_finite()));
            }
            assert!(seen.len() > 150);
            assert_ne!(f.id('A'), f.id('B'));
        }
    }
}
