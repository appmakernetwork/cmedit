//! Collect positioned characters before laying out anchored chunks. This
//! lets child spans override a parent position list without losing its index.
use super::*;
struct Track {
    segments: Vec<(f32, Point, Point)>,
    length: f32,
    start: f32,
}
impl Track {
    fn build(
        path: &Path,
        transform: Matrix,
        start: &str,
        em: f32,
        work: &mut Work<'_>,
    ) -> Option<Self> {
        // The text layout uses 16 equal parameter steps per Bézier.
        // Rendering can change its flattening tolerance at each zoom
        // without changing where a character sits on the curve.
        let mut segments = vec![];
        let mut total = 0.;
        let mut origin = None;
        let mut prev = Point::default();
        for &verb in &path.0 {
            if let Verb::Move(p) = verb {
                if origin.is_some() {
                    break;
                }
                prev = transform.map(p);
                origin = Some(prev);
                continue;
            }
            let steps = if matches!(verb, Verb::Cubic(..)) {
                16
            } else {
                1
            };
            if !work.charge((steps / 4).max(1)) {
                return None;
            }
            if segments.len() + steps > 262_144 {
                work.warn("SVG text path limit reached");
                return None;
            }
            let origin_of_piece = prev;
            let mut line = |p: Point| {
                let delta = p - prev;
                let length = delta.length();
                if length > 0. && length.is_finite() {
                    segments.push((total, prev, delta * length.recip()));
                    total += length;
                }
                prev = p;
            };
            match verb {
                Verb::Line(p) => line(transform.map(p)),
                Verb::Close => line(origin?),
                Verb::Cubic(a, b, c) => {
                    let [a, b, c] = [a, b, c].map(|p| transform.map(p));
                    let p0 = origin_of_piece;
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        let z = 1. - t;
                        line(
                            p0 * (z * z * z)
                                + a * (3. * z * z * t)
                                + b * (3. * z * t * t)
                                + c * (t * t * t),
                        );
                    }
                }
                Verb::Move(_) => unreachable!(),
            }
        }
        if segments.is_empty() || !total.is_finite() {
            return None;
        }
        Some(Self {
            segments,
            length: total,
            start: length(start, total, em).unwrap_or(0.),
        })
    }
    fn at(&self, x: f32) -> Option<(Point, Point)> {
        if !(0. ..=self.length).contains(&x) {
            return None;
        }
        let i = self.segments.partition_point(|p| p.0 <= x).checked_sub(1)?;
        let (t, p, v) = self.segments[i];
        Some((p + v * (x - t), v))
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
    track: Option<usize>,
    italic: bool,
    bold: bool,
}
struct Character {
    c: char,
    gid: usize,
    face: u16,
    run: usize,
    x: Option<f32>,
    y: Option<f32>,
    position: Point,
    width: f32,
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
            let style = self.definition(j, st);
            let Some(path) = self.shape(j, &style) else {
                return;
            };
            let transform = path::transform(self.get(j).get("transform")).unwrap_or_default();
            let Some(t) = Track::build(&path, transform, e.get("startOffset"), st.em, self.work)
            else {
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
        let primary = self.work.fonts.select(family, bold, italic);
        let mut fallback: Option<Vec<u16>> = None;
        let preserve =
            st.prop("xml:space") == "preserve" || st.prop("white-space").starts_with("pre");
        let kern = st.prop("font-kerning") != "none";
        let spacing = st.d(st.prop("letter-spacing"));
        let word = st.d(st.prop("word-spacing"));
        block.runs.push(Run {
            id: i,
            style: st.clone(),
            track,
            bold,
            italic,
        });
        block.stack.push(Positions::new(e, st, block.letters.len()));
        for &j in &e.children {
            let el = self.get(j);
            if el.tag.is_empty() {
                for c in el.text().chars() {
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
                    // Absolute positions on the containing text are
                    // ignored on a path. Relative offsets still apply.
                    if track.is_some() {
                        x = None;
                        y = None;
                    }
                    let (face, gid) = if let Some(gid) = self.work.fonts.get(primary).glyph(c) {
                        (primary, gid)
                    } else {
                        let faces = fallback.get_or_insert_with(|| {
                            let mut faces = Vec::new();
                            let names = if family.len() <= 512 { family } else { "" };
                            for name in names.split(',').take(12).chain([
                                "sans-serif",
                                "serif",
                                "monospace",
                            ]) {
                                let name = name.trim().trim_matches(['\'', '"']);
                                if name.is_empty() {
                                    continue;
                                }
                                let id = self.work.fonts.select(name, bold, italic);
                                if id != primary && !faces.contains(&id) {
                                    faces.push(id);
                                }
                            }
                            faces
                        });
                        faces
                            .iter()
                            .find_map(|&id| self.work.fonts.get(id).glyph(c).map(|gid| (id, gid)))
                            .unwrap_or((primary, 0))
                    };
                    if self.work.fonts.get(face).count == 0 {
                        self.work.warn("SVG text omitted: no font available");
                    }
                    let font = self.work.fonts.get(face);
                    let k = block
                        .letters
                        .last()
                        .filter(|g| {
                            kern && dx.is_none()
                                && x.is_none()
                                && y.is_none()
                                && g.face == face
                                && (track.is_none() || block.runs[g.run].track == track)
                        })
                        .map_or(0., |g| font.kern(g.gid, gid) * st.em);
                    let width = if gid == 0 {
                        0.5 * st.em
                    } else {
                        font.advance(gid) * st.em
                    };
                    let advance = width + spacing + if c == ' ' { word } else { 0. };
                    block.letters.push(Character {
                        c,
                        gid,
                        face,
                        run,
                        x,
                        y,
                        width,
                        position: Point::new(dx.unwrap_or(k), dy.unwrap_or(0.)),
                        angle: rotate.unwrap_or(0.).to_radians(),
                        advance,
                    })
                }
            } else if matches!(el.tag, "a" | "tspan" | "textPath") && el.get("display") != "none" {
                self.collect(j, &st.child(el), block, track)
            }
        }
        block.stack.pop();
    }
    fn glyph_path(&mut self, g: &Character) -> Option<Arc<Path>> {
        let key = (g.face, g.gid);
        if let Some(p) = self.glyphs.get(&key) {
            return Some(p.clone());
        }
        let p = self
            .work
            .geometry(self.work.fonts.get(g.face).path(g.gid))?;
        self.glyphs.insert(key, p.clone());
        Some(p)
    }

    fn text_run(&mut self, block: &Block<'a>, chars: &[Character]) -> Option<Node> {
        let run = &block.runs[chars[0].run];
        let st = &run.style;
        if st.em <= 0. || !st.visible() {
            return None;
        }
        let outlines = !st.clip
            && (!matches!(st.prop("stroke"), "" | "none") || st.prop("fill").starts_with("url("));
        let ink = if st.clip || outlines {
            WHITE
        } else {
            let fill = match st.prop("fill") {
                "" => BLACK,
                value => color(value, st.current)?,
            };
            values::alpha(fill, opacity(st.prop("fill-opacity")))
        };
        // Small upright labels benefit from grid fitting. For larger
        // lettering preserve the outline proportions as the SVG scales.
        // Geometric precision bypasses even quarter-pixel mask snapping.
        let rendering = st.prop("text-rendering");
        let hint_ppem = match rendering {
            "optimizeLegibility" => 96,
            "optimizeSpeed" => 0,
            _ => 14,
        };
        let mut out = vec![];
        let mut shape = Path::default();
        for g in chars {
            if !self.work.charge(1) {
                break;
            }
            if g.c.is_whitespace() || g.gid == 0 {
                continue;
            }
            let Some(m) = block.transform(g) else {
                continue;
            };
            let path = self.glyph_path(g)?;
            let face = self.work.fonts.get(g.face);
            let slant = if run.italic && !face.italic {
                -0.18 * st.em
            } else {
                0.
            };
            let scale = Matrix(st.em, 0., slant, st.em, 0., 0.);
            if outlines {
                // All glyphs in the run share one paint coordinate
                // system. Never restart a gradient at each character.
                if shape.0.len() + path.0.len() > self.work.verbs {
                    self.work.warn("SVG path limit reached");
                    self.work.steps = 0;
                    return None;
                }
                shape.0.extend(path.map(m * scale).0);
                continue;
            }
            let glyph = Node::fill(path.clone(), ink).at(m * scale);
            out.push(
                if !st.clip && run.track.is_none() && rendering != "geometricPrecision" {
                    let mut glyph = glyph.glyph(self.work.fonts.shared(g.face), g.gid);
                    glyph.hint_ppem = hint_ppem;
                    glyph
                } else {
                    glyph
                },
            );
            if !st.clip && run.bold && !face.bold {
                out.push(Node::fill(path, ink).at(m * Matrix::translate(st.em * 0.035, 0.) * scale))
            }
        }
        let decoration = st.prop("text-decoration");
        if run.track.is_none() && !st.clip && !decoration.is_empty() {
            let (left, right) = extents(chars);
            let y = chars[0].position.y;
            if right > left {
                for kind in decoration.split_ascii_whitespace().take(4) {
                    let off = match kind {
                        "underline" => 0.1,
                        "overline" => -0.8,
                        "line-through" => -0.3,
                        _ => continue,
                    };
                    let line =
                        Path::rect(Rect::new(left, y + off * st.em, right - left, st.em / 16.));
                    if outlines {
                        shape.0.extend(line.0)
                    } else {
                        out.push(Node::fill(line, ink))
                    }
                }
            }
        }
        if outlines {
            let path = self.work.geometry(shape)?;
            let bbox = path.bounds()?;
            self.paint_shape(run.id, st, path, bbox)
        } else {
            combine(out)
        }
    }

    pub(super) fn text(&mut self, i: usize, st: &Style<'a>) -> Option<Node> {
        let mut block = Block::default();
        self.collect(i, st, &mut block, None);
        if block.last_space {
            block.letters.pop();
        }
        block.layout(&self.work.fonts);
        let mut out = vec![];
        for chars in block.letters.chunk_by(|a, b| a.run == b.run) {
            if self.work.steps == 0 {
                break;
            }
            let run = &block.runs[chars[0].run];
            if let Some(node) = self.text_run(&block, chars) {
                out.push(if run.id == i {
                    node
                } else {
                    node.alpha(run.style.alpha)
                })
            }
        }
        combine(out)
    }
}

fn extents(chars: &[Character]) -> (f32, f32) {
    chars
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), g| {
            (lo.min(g.position.x), hi.max(g.position.x + g.advance))
        })
}

impl Block<'_> {
    // Resolve the pen before anchoring. A child span can start a new
    // chunk without changing the unanchored pen of its siblings.
    fn layout(&mut self, fonts: &font::Book<'_>) {
        let mut pen = Point::default();
        let mut previous: Option<usize> = None;
        let mut start = 0;
        for i in 0..self.letters.len() {
            let g = &self.letters[i];
            let track = self.runs[g.run].track;
            let entering = track.is_some() && track != previous;
            if i > start && (entering || g.x.is_some() || g.y.is_some()) {
                self.anchor(start, i);
                start = i;
            }
            if let Some(id) = track.filter(|_| entering) {
                pen = Point::new(self.tracks[id].start, 0.);
            } else if track != previous
                && let Some(id) = previous
            {
                let path = &self.tracks[id];
                if let Some((end, _)) = path.at(pen.x.min(path.length)) {
                    pen = end
                }
            }
            previous = track;
            let g = &mut self.letters[i];
            pen = Point::new(g.x.unwrap_or(pen.x), g.y.unwrap_or(pen.y)) + g.position;
            let metrics = fonts.get(g.face).metrics;
            let st = &self.runs[g.run].style;
            let baseline = match st.prop("dominant-baseline") {
                "middle" => 0.25,
                "central" => (metrics.ascent + metrics.descent) * 0.5,
                "hanging" => metrics.ascent * 0.8,
                "text-before-edge" | "text-top" | "before-edge" => metrics.ascent,
                "text-after-edge" | "text-bottom" | "after-edge" | "ideographic" => metrics.descent,
                "mathematical" => metrics.ascent * 0.5,
                _ => 0.,
            };
            g.position = Point::new(pen.x, pen.y + st.em * baseline + st.shift);
            pen.x += g.advance;
        }
        if start < self.letters.len() {
            self.anchor(start, self.letters.len())
        }
    }

    fn anchor(&mut self, start: usize, end: usize) {
        let chars = &mut self.letters[start..end];
        let factor = match self.runs[chars[0].run].style.prop("text-anchor") {
            "middle" => 0.5,
            "end" => 1.,
            _ => return,
        };
        let (lo, hi) = extents(chars);
        for c in chars {
            c.position.x -= (hi - lo) * factor;
        }
    }

    fn transform(&self, g: &Character) -> Option<Matrix> {
        let Point { x, y } = g.position;
        let pivot = if let Some(track) = self.runs[g.run].track {
            // Letter and word spacing advance the pen, but the tangent
            // belongs at the midpoint of the glyph's own advance.
            let mid = g.width * 0.5;
            let (p, v) = self.tracks[track].at(x + mid)?;
            Matrix(v.x, v.y, -v.y, v.x, p.x, p.y) * Matrix::translate(-mid, y)
        } else {
            Matrix::translate(x, y)
        };
        Some(pivot * Matrix::rotate(g.angle))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_rendering_inherits_and_preserves_distinct_hinting_modes() {
        fn collect(nodes: &[Node], modes: &mut Vec<Option<u8>>) {
            for n in nodes {
                match &n.op {
                    Kind::Group(g) => collect(&g.children, modes),
                    Kind::Fill(..) => modes.push(n.glyph.as_ref().map(|_| n.hint_ppem)),
                    _ => {}
                }
            }
        }
        let scene=parse(br#"<svg width="240" height="100">
        <style>.natural {text-rendering:geometricPrecision}</style>
        <text x="4" y="24">A</text>
        <g text-rendering="optimizeLegibility">
         <text x="20" y="24">A<tspan class="natural">A</tspan><tspan style="text-rendering:optimizeSpeed">A</tspan></text>
        </g>
        </svg>"#).unwrap();
        let mut modes = vec![];
        collect(&scene.nodes, &mut modes);
        assert_eq!(modes, [Some(14), Some(96), None, Some(0)]);
    }
}
