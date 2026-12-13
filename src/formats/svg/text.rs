//! Collect positioned characters before laying out anchored chunks. This
//! lets child spans override a parent position list without losing its index.
use super::*;
struct Track {
    segments: Vec<(f32, Point, Point)>,
    length: f32,
    start: f32,
}
impl Track {
    fn build(p: &Path, start: &str, em: f32) -> Option<Self> {
        let mut segments = vec![];
        let mut total = 0.;
        for c in p.contours(0.1)? {
            for pair in c.points.windows(2) {
                let v = pair[1] - pair[0];
                if v.length() < 1e-6 {
                    continue;
                }
                segments.push((total, pair[0], v.unit()));
                total += v.length()
            }
        }
        Some(Self {
            segments,
            length: total,
            start: length(start, total, em).unwrap_or(0.),
        })
    }
    fn at(&self, x: f32) -> Option<(Point, f32)> {
        let x = x + self.start;
        if x < 0. || x > self.length {
            return None;
        }
        let i = self.segments.partition_point(|p| p.0 <= x).checked_sub(1)?;
        let (t, p, v) = self.segments[i];
        Some((p + v * (x - t), v.y.atan2(v.x)))
    }
}
struct Positions {
    start: usize,
    x: Vec<f32>,
    y: Vec<f32>,
    dx: Vec<f32>,
    dy: Vec<f32>,
    rotate: Vec<f32>,
}
impl Positions {
    fn new(e: &Element, st: &Style<'_>, start: usize) -> Self {
        let list = |key, base| {
            e.get(key)
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .filter_map(|s| length(s, base, st.em))
                .take(200_000)
                .collect()
        };
        Self {
            start,
            x: list("x", st.size.x),
            y: list("y", st.size.y),
            dx: list("dx", st.size.x),
            dy: list("dy", st.size.y),
            rotate: path::list(e.get("rotate"), 200_000),
        }
    }
}
struct Run<'a> {
    id: usize,
    style: Style<'a>,
    face: u8,
    track: Option<usize>,
    italic: bool,
    bold: bool,
}
struct Character {
    c: char,
    gid: usize,
    run: usize,
    x: Option<f32>,
    y: Option<f32>,
    dx: f32,
    dy: f32,
    angle: f32,
    advance: f32,
}
#[derive(Default)]
struct Block<'a> {
    runs: Vec<Run<'a>>,
    letters: Vec<Character>,
    stack: Vec<Positions>,
    tracks: Vec<Track>,
    last_space: bool,
}
impl<'a> Builder<'a, '_, '_> {
    fn collect(
        &mut self,
        i: usize,
        st: &Style<'a>,
        block: &mut Block<'a>,
        mut track: Option<usize>,
    ) {
        if block.stack.len() >= 24 || self.work.chars == 0 || !self.work.charge(1) {
            return;
        }
        let e = self.get(i);
        if e.tag == "textPath" {
            let Some(j) = self.tree.by_id(e.href()) else {
                return;
            };
            let Some(path) = self.shape(j, st) else {
                return;
            };
            if !self.work.charge(path.0.len() / 4) {
                return;
            }
            let p = path.map(path::transform(self.get(j).get("transform")).unwrap_or_default());
            let Some(t) = Track::build(&p, e.get("startOffset"), st.em) else {
                return;
            };
            track = Some(block.tracks.len());
            block.tracks.push(t);
        }
        let run = block.runs.len();
        let family = match st.prop("font-family") {
            "" => "serif",
            s => s,
        };
        let bold = matches!(
            st.prop("font-weight"),
            "bold" | "bolder" | "600" | "700" | "800" | "900"
        );
        let italic = matches!(st.prop("font-style"), "italic" | "oblique");
        let face = self.work.fonts.select(family, bold, italic);
        let bold = bold && !self.work.fonts.get(face).bold;
        let italic = italic && !self.work.fonts.get(face).italic;
        let preserve =
            st.prop("xml:space") == "preserve" || st.prop("white-space").starts_with("pre");
        let kern = st.prop("font-kerning") != "none";
        let spacing = st.d(st.prop("letter-spacing"));
        let word = st.d(st.prop("word-spacing"));
        block.runs.push(Run {
            id: i,
            style: st.clone(),
            face,
            track,
            bold,
            italic,
        });
        block.stack.push(Positions::new(e, st, block.letters.len()));
        for &j in &e.children {
            let el = self.get(j);
            if el.tag.is_empty() {
                for c in el.text.chars() {
                    if self.work.chars == 0 {
                        self.work.warn("SVG text limit");
                        break;
                    }
                    self.work.chars -= 1;
                    let c = if c.is_ascii_whitespace() { ' ' } else { c };
                    if c == ' ' && !preserve && (block.letters.is_empty() || block.last_space) {
                        continue;
                    }
                    block.last_space = c == ' ' && !preserve;
                    let mut x = None;
                    let mut y = None;
                    let mut dx = None;
                    let mut dy = None;
                    let mut rotate = None;
                    let index = block.letters.len();
                    for p in block.stack.iter().rev() {
                        let n = index - p.start;
                        x = x.or_else(|| p.x.get(n).copied());
                        y = y.or_else(|| p.y.get(n).copied());
                        dx = dx.or_else(|| p.dx.get(n).copied());
                        dy = dy.or_else(|| p.dy.get(n).copied());
                        rotate =
                            rotate.or_else(|| p.rotate.get(n).or_else(|| p.rotate.last()).copied());
                    }
                    let font = self.work.fonts.get(face);
                    let gid = font.glyph(c).unwrap_or(0);
                    let k = block
                        .letters
                        .last()
                        .filter(|g| kern && g.run == run && x.is_none() && y.is_none())
                        .map_or(0., |g| font.kern(g.gid, gid) * st.em);
                    let adv = font.advance(gid) * st.em;
                    let advance = adv + spacing + if c == ' ' { word } else { 0. };
                    block.letters.push(Character {
                        c,
                        gid,
                        run,
                        x,
                        y,
                        dx: dx.unwrap_or(0.) + k,
                        dy: dy.unwrap_or(0.),
                        angle: rotate.unwrap_or(0.).to_radians(),
                        advance,
                    })
                }
            } else if matches!(el.tag.as_str(), "a" | "tspan" | "textPath")
                && el.get("display") != "none"
            {
                self.collect(j, &st.child(el), block, track)
            }
        }
        block.stack.pop();
    }
    fn letter(&mut self, g: &Character, run: &Run<'a>, m: Matrix) -> Option<Node> {
        let st = &run.style;
        if g.c.is_whitespace() || st.em <= 0. || !st.visible() {
            return None;
        }
        let key = (run.face, g.gid);
        let path = if let Some(path) = self.glyphs.get(&key) {
            path.clone()
        } else {
            let p = self
                .work
                .geometry(self.work.fonts.get(run.face).path(g.gid))?;
            self.glyphs.insert(key, p.clone());
            p
        };
        let scale = Matrix(
            st.em,
            0.,
            if run.italic { -0.18 * st.em } else { 0. },
            st.em,
            0.,
            0.,
        );
        let mut out = vec![];
        if st.clip {
            out.push(Node::fill(path, WHITE).at(scale))
        } else if !matches!(st.prop("stroke"), "" | "none") || st.prop("fill").starts_with("url(") {
            let glyph = self.work.geometry(path.map(m * scale))?;
            let bbox = glyph.bounds()?;
            return self.paint_shape(run.id, st, glyph, bbox);
        } else {
            let fill = if st.prop("fill").is_empty() {
                BLACK
            } else {
                color(st.prop("fill"), st.current)?
            };
            let ink = values::alpha(fill, opacity(st.prop("fill-opacity")));
            let fill = Node::fill(path.clone(), ink).at(scale);
            out.push(if run.track.is_none() {
                fill.glyph(self.work.fonts.shared(run.face), g.gid)
            } else {
                fill
            });
            if run.bold {
                out.push(Node::fill(path, ink).at(Matrix::translate(st.em * 0.035, 0.) * scale))
            }
            for kind in st.prop("text-decoration").split_ascii_whitespace() {
                let y = match kind {
                    "underline" => 0.09,
                    "line-through" => -0.29,
                    "overline" => -0.85,
                    _ => continue,
                };
                out.push(Node::fill(
                    Path::rect(Rect::new(0., y * st.em, g.advance, 0.055 * st.em)),
                    ink,
                ))
            }
        }
        combine(out).map(|node| node.at(m))
    }
    pub(super) fn text(&mut self, i: usize, st: &Style<'a>) -> Option<Node> {
        let mut block = Block::default();
        self.collect(i, st, &mut block, None);
        if block.last_space {
            block.letters.pop();
        }
        let mut at = 0;
        let (mut x, mut y) = (0., 0.);
        let mut out = vec![];
        let mut last_track = None;
        while at < block.letters.len() && self.work.steps > 0 {
            let g = &block.letters[at];
            let first = &block.runs[g.run];
            let mut end = at + 1;
            while end < block.letters.len() {
                let next = &block.letters[end];
                if next.x.is_some() || next.y.is_some() || block.runs[next.run].track != first.track
                {
                    break;
                }
                end += 1;
            }
            if first.track != last_track {
                x = 0.;
                y = 0.;
                last_track = first.track
            }
            let span = &block.letters[at..end];
            let width = span.iter().map(|c| c.advance + c.dx).sum::<f32>();
            let anchor = match first.style.prop("text-anchor") {
                "middle" => 0.5,
                "end" => 1.,
                _ => 0.,
            };
            x = g.x.unwrap_or(x) - width * anchor;
            y = g.y.unwrap_or(y);
            for g in span {
                if !self.work.charge(1) {
                    break;
                }
                let run = &block.runs[g.run];
                x += g.dx;
                y += g.dy;
                let baseline = run.style.em
                    * match run.style.prop("dominant-baseline") {
                        "central" | "middle" => 0.34,
                        "hanging" => 0.78,
                        "text-before-edge" => 0.88,
                        "text-after-edge" => -0.2,
                        _ => 0.,
                    };
                let pivot = if let Some(t) = run.track {
                    let mid = g.advance * 0.5;
                    block.tracks[t].at(x + mid).map(|(p, r)| {
                        Matrix::translate(p.x, p.y)
                            * Matrix::rotate(r)
                            * Matrix::translate(-mid, y + baseline)
                    })
                } else {
                    Some(Matrix::translate(x, y + baseline))
                };
                if let Some(m) = pivot
                    && let Some(node) = self.letter(g, run, m * Matrix::rotate(g.angle))
                {
                    out.push(if run.id != i {
                        node.alpha(run.style.alpha)
                    } else {
                        node
                    })
                }
                x += g.advance
            }
            at = end;
        }
        combine(out)
    }
}
