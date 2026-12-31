//! Measure paths in text coordinates. The same baseline and tangent must
//! survive zooming, regardless of how finely the renderer flattens the ink.
use super::*;

const MAX_PIECES: usize = 262_144;

// Each interval records its end in both distance and curve parameter.
// Keep one copy of the original geometry rather than expanded control points.
struct Piece {
    end: f64,
    verb: u32,
    t: f32,
}

pub(super) struct Track {
    path: Arc<Path>,
    matrix: Matrix,
    pieces: Vec<Piece>,
    start: f64,
    closed: bool,
    reversed: bool,
}

#[derive(Clone, Copy)]
struct Cubic(Point, Point, Point, Point);

#[derive(Clone, Copy)]
struct Sample {
    t: f32,
    v: Point,
    speed: f32,
}

impl Cubic {
    fn sample(self, t: f32) -> Sample {
        let Self(p, a, b, q) = self;
        let u = 1. - t;
        // One third of the derivative. Restore the factor for lengths.
        let v = (a - p) * (u * u) + (b - a) * (2. * u * t) + (q - b) * (t * t);
        Sample {
            t,
            v,
            speed: v.length(),
        }
    }

    fn measure(
        self,
        left: Sample,
        right: Sample,
        depth: u8,
        append: &mut impl FnMut(f32, f32) -> Option<()>,
    ) -> Option<()> {
        let mid = self.sample((left.t + right.t) * 0.5);
        // Start with eight intervals. Split again near reversals and
        // whenever the direction changes by more than about 11 degrees
        // on either half. Depth limits apply even at a sharp cusp.
        let bends = || {
            let turns = |a: Sample, b: Sample| a.v.dot(b.v) < 0.98 * a.speed * b.speed;
            // The derivative is quadratic. Its control vector can face
            // backwards even when all three samples agree (two close
            // reversals). Also catch a zero-speed midpoint at a cusp.
            let control = mid.v * 4. - (left.v + right.v);
            turns(left, mid)
                || turns(mid, right)
                || control.dot(mid.v) < 0.
                || left.v.dot(right.v) < 0.
        };
        if depth < 3 || depth < 10 && bends() {
            self.measure(left, mid, depth + 1, append)?;
            self.measure(mid, right, depth + 1, append)
        } else {
            // Simpson's rule integrates speed exactly for a straight
            // cubic travelling in one direction, even at variable speed.
            let len = (right.t - left.t) * (left.speed + 4. * mid.speed + right.speed) * 0.5;
            append(right.t, len)
        }
    }

    fn at(self, t0: f32, t1: f32, span: f32, goal: f32) -> (Point, Point) {
        let t = if goal <= 0. {
            t0
        } else if goal >= span {
            t1
        } else {
            // Interpolate cumulative distance using the two endpoint
            // speeds. Limiting both Hermite slopes to 3× the secant keeps
            // it monotone. Invert by bisection to allow zero speed.
            let slope = |t| (self.sample(t).speed * (t1 - t0) * 3.).min(3. * span);
            let (a, b) = (slope(t0), slope(t1));
            let (mut lo, mut hi) = (0., 1.);
            for _ in 0..16 {
                let u = (lo + hi) * 0.5;
                let s = u * (a + u * (3. * span - 2. * a - b + u * (a + b - 2. * span)));
                if s < goal { lo = u } else { hi = u }
            }
            t0 + (lo + hi) * 0.5 * (t1 - t0)
        };
        let Self(p, a, b, q) = self;
        let u = 1. - t;
        let at = p * (u * u * u) + a * (3. * u * u * t) + b * (3. * u * t * t) + q * (t * t * t);
        let mut v = self.sample(t).v;
        if v == Point::default() {
            // At a stationary point approach from inside the selected
            // interval. Reversing the path also reverses this choice.
            v = ((b - a) - (a - p)) * u + ((q - b) - (b - a)) * t;
            if t == t1 {
                v = v * -1.;
            }
            if v == Point::default() {
                v = q - p;
            }
        }
        (at, v.unit())
    }
}

fn endpoint(verb: Verb, first: Point) -> Point {
    match verb {
        Verb::Move(p) | Verb::Line(p) | Verb::Cubic(_, _, p) => p,
        Verb::Close => first,
    }
}

impl Track {
    fn build(
        path: Arc<Path>,
        matrix: Matrix,
        e: &Element,
        em: f32,
        mut author_length: &str,
        work: &mut Work<'_>,
    ) -> Option<Self> {
        let &Verb::Move(first) = path.0.first()? else {
            return None;
        };
        let mut pieces = vec![];
        let mut total = 0.;
        let mut closed = false;
        let mut prev = matrix.map(first);
        for (i, &verb) in path.0.iter().enumerate().skip(1) {
            if matches!(verb, Verb::Move(_)) {
                break;
            }
            closed = matches!(verb, Verb::Close) && i + 1 == path.0.len();
            let p = matrix.map(endpoint(verb, first));
            let mut count = 0usize;
            let mut append = |t: f32, len: f32| {
                // Charge even discarded zero-length intervals.
                if !len.is_finite() || count.is_multiple_of(4) && !work.charge(1) {
                    return None;
                }
                count += 1;
                let end = total + f64::from(len);
                if end > total {
                    if pieces.len() >= MAX_PIECES {
                        work.warn("SVG text path limit reached");
                        return None;
                    }
                    pieces.push(Piece {
                        end,
                        verb: i as u32,
                        t,
                    });
                    total = end;
                }
                Some(())
            };
            if let Verb::Cubic(a, b, _) = verb {
                let curve = Cubic(prev, matrix.map(a), matrix.map(b), p);
                curve.measure(curve.sample(0.), curve.sample(1.), 0, &mut append)?;
            } else {
                append(1., (p - prev).length())?;
            }
            prev = p;
        }
        if total <= 0. {
            return None;
        }
        // Percentages already describe a fraction of the measured path.
        // Only absolute start offsets need pathLength calibration.
        let value = e.get("startOffset");
        let mut start = f64::from(length(value, 100., em).unwrap_or(0.));
        if value.trim_end().ends_with('%') {
            start = total * (start / 100.);
        } else if start != 0.
            && let Some(n) = path::number(&mut author_length)
            && author_length.trim().is_empty()
            && n >= 0.
        {
            if n == 0. {
                return None;
            }
            start *= total / f64::from(n);
        }
        if closed {
            start = start.rem_euclid(total);
        }
        Some(Self {
            path,
            matrix,
            pieces,
            start,
            closed,
            reversed: e.get("side") == "right",
        })
    }

    fn length(&self) -> f64 {
        self.pieces.last().unwrap().end
    }

    fn locate(&self, d: f64) -> (Point, Point) {
        let d = if self.reversed { self.length() - d } else { d };
        let i = self
            .pieces
            .partition_point(|piece| {
                if self.reversed {
                    piece.end < d
                } else {
                    piece.end <= d
                }
            })
            .min(self.pieces.len() - 1);
        let step = &self.pieces[i];
        let previous = self.pieces[..i].last();
        let before = previous.map_or(0., |prev| prev.end);
        let j = step.verb as usize;
        let verbs = &self.path.0;
        let first = endpoint(verbs[0], Point::default());
        let point = |k| self.matrix.map(endpoint(verbs[k], first));
        let (p, q) = (point(j - 1), point(j));
        let offset = (d - before) as f32;
        let (pos, v) = if let Verb::Cubic(a, b, _) = verbs[j] {
            let t = previous.filter(|c| c.verb == step.verb).map_or(0., |c| c.t);
            Cubic(p, self.matrix.map(a), self.matrix.map(b), q).at(
                t,
                step.t,
                (step.end - before) as f32,
                offset,
            )
        } else {
            let dir = (q - p).unit();
            (if d == step.end { q } else { p + dir * offset }, dir)
        };
        (pos, if self.reversed { v * -1. } else { v })
    }

    fn interval(&self, anchor: f32) -> (f64, f64) {
        let len = self.length();
        if self.closed {
            // One circuit, centred on the offset for a middle anchor.
            let from = -len * f64::from(anchor);
            (from, from + len)
        } else {
            (-self.start, len - self.start)
        }
    }

    fn on_path(&self, x: f64) -> (Point, Point) {
        let d = self.start + x;
        self.locate(if self.closed {
            d.rem_euclid(self.length())
        } else {
            d
        })
    }

    pub(super) fn at(&self, mid: f32, anchor: f32) -> Option<(Point, Point)> {
        let (from, to) = self.interval(anchor);
        let mid = f64::from(mid);
        (from..=to).contains(&mid).then(|| self.on_path(mid))
    }

    /// Trace the two edges of each decoration on the same normals as
    /// the glyphs. Exclude off-path glyphs and keep spaces inside the line.
    pub(super) fn decoration(
        &self,
        chars: &[Character],
        run: &Run<'_>,
        bar: (f32, f32),
        work: &mut Work<'_>,
    ) -> Option<Path> {
        let (from, to) = self.interval(run.anchor);
        let em = run.style.em;
        let mut path = Path::default();
        let mut lower = vec![];
        for row in chars.chunk_by(|a, b| a.position.y == b.position.y) {
            let mut left = to;
            let mut right = from;
            for g in row {
                if (from..=to).contains(&f64::from(g.position.x + g.width * 0.5)) {
                    let x = f64::from(g.position.x);
                    let end = x + f64::from(g.advance);
                    left = left.min(x).min(end);
                    right = right.max(x).max(end);
                }
            }
            let (a, b) = (left.max(from), right.min(to));
            if a >= b {
                continue;
            }
            // Work in ems rather than output pixels to keep zoom stable.
            let steps = if self.pieces.len() == 1 {
                1
            } else {
                ((b - a) * 12. / f64::from(em)).ceil().max(1.) as usize
            };
            if steps > 8192 || !work.charge(steps) || path.0.len() + 2 * steps + 3 > work.verbs {
                work.warn("SVG text decoration limit");
                return None;
            }
            let y = row[0].position.y + em * bar.0;
            lower.clear();
            for i in 0..=steps {
                let (point, dir) = self.on_path(a + (b - a) * i as f64 / steps as f64);
                let top = point + dir.normal() * y;
                if i == 0 {
                    path.mov(top);
                } else {
                    path.line(top);
                }
                lower.push(top + dir.normal() * (em * bar.1));
            }
            for &p in lower.iter().rev() {
                path.line(p)
            }
            path.close();
        }
        (!path.0.is_empty()).then_some(path)
    }

    pub(super) fn after(&self) -> Point {
        self.locate(if self.closed {
            self.start
        } else {
            self.length()
        })
        .0
    }
}

impl<'a> Builder<'a, '_, '_> {
    pub(super) fn text_track(&mut self, e: &Element, st: &Style<'a>) -> Option<Track> {
        if let Some(data) = e.attr("path") {
            if !self.work.charge(data.len().div_ceil(64)) {
                return None;
            }
            let path = path::data(data);
            if matches!(path.0.get(1), Some(Verb::Line(_) | Verb::Cubic(..))) {
                let path = self.work.geometry(path)?;
                return Track::build(path, Matrix::ID, e, st.em, "", self.work);
            }
        }
        let j = self.tree.by_id(e.href())?;
        let path = self.shape(j, &self.definition(j, st))?;
        let target = self.get(j);
        let matrix = path::transform(target.get("transform")).unwrap_or_default();
        Track::build(path, matrix, e, st.em, target.get("pathLength"), self.work)
    }
}
