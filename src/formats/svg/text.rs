//! Collect positioned characters before laying out anchored chunks. This
//! lets child spans override a parent position list without losing its index.
use super::*;
mod track;
use track::Track;

struct Positions {
    path: bool,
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
            path: e.tag == "textPath",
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
    anchor: f32,
    italic: bool,
    bold: bool,
    kern: bool,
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
    stretch: f32,
    fitted: bool,
    gap_after: bool,
}
struct Fit {
    start: usize,
    end: usize,
    length: f32,
    stretch: bool,
}
#[derive(Default)]
struct Block<'a> {
    runs: Vec<Run<'a>>,
    letters: Vec<Character>,
    stack: Vec<Positions>,
    tracks: Vec<Track>,
    fits: Vec<Fit>,
    breaks: usize,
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
            let Some(t) = self.text_track(e, st) else {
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
        let mut select = fallback::selector(family, bold, italic);
        let preserve =
            st.prop("xml:space") == "preserve" || st.prop("white-space").starts_with("pre");
        let kern = st.prop("font-kerning") != "none";
        let spacing = st.d(st.prop("letter-spacing"));
        let word = st.d(st.prop("word-spacing"));
        block.runs.push(Run {
            id: i,
            style: st.clone(),
            track,
            anchor: match st.prop("text-anchor") {
                "middle" => 0.5,
                "end" => 1.,
                _ => 0.,
            },
            bold,
            italic,
            kern,
        });
        let start = block.letters.len();
        let breaks = block.breaks;
        block.stack.push(Positions::new(e, st, start));
        for &j in &e.children {
            let el = self.get(j);
            if el.tag.is_empty() {
                for c in el.text().chars() {
                    if self.work.chars == 0 {
                        self.work.warn("SVG text limit");
                        break;
                    }
                    self.work.chars -= 1;
                    if fallback::format_char(c) {
                        continue;
                    }
                    if preserve && matches!(c, '\n' | '\r') {
                        block.breaks += 1;
                    }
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
                    // The path establishes its own coordinate system.
                    // A nested tspan can still set absolute path distances.
                    let mut detached = false;
                    for p in block.stack.iter().rev() {
                        let n = index - p.start;
                        detached |= p.path;
                        if !detached {
                            x = x.or_else(|| p.x.get(n).copied());
                        }
                        if track.is_none() {
                            y = y.or_else(|| p.y.get(n).copied());
                        }
                        dx = dx.or_else(|| p.dx.get(n).copied());
                        dy = dy.or_else(|| p.dy.get(n).copied());
                        rotate =
                            rotate.or_else(|| p.rotate.get(n).or_else(|| p.rotate.last()).copied());
                    }
                    let (face, gid) = select(&mut self.work.fonts, c);
                    if self.work.fonts.get(face).count == 0 {
                        self.work.warn("SVG text omitted: no font available");
                    } else if gid == 0 && !c.is_whitespace() {
                        self.work.warn("SVG text omitted: missing glyph");
                    }
                    let font = self.work.fonts.get(face);
                    if kern
                        && gid != 0
                        && dx.is_none()
                        && x.is_none()
                        && y.is_none()
                        && let Some(prev) = block.letters.last_mut()
                        && prev.face == face
                        && prev.gid != 0
                        && (prev.run == run || block.runs[prev.run].joins(track, st.em))
                    {
                        // GPOS adjusts the leading glyph's advance. On a
                        // curve that moves its midpoint as well as the pen.
                        let adjustment = font.pair_adjustment(prev.gid, gid) * st.em;
                        prev.width += adjustment;
                        prev.advance += adjustment;
                    }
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
                        position: Point::new(dx.unwrap_or(0.), dy.unwrap_or(0.)),
                        angle: rotate.unwrap_or(0.).to_radians(),
                        advance,
                        stretch: 1.,
                        fitted: false,
                        gap_after: true,
                    })
                }
            } else if matches!(el.tag, "a" | "tspan" | "textPath") && el.get("display") != "none" {
                self.collect(j, &st.child(el), block, track)
            }
        }
        block.stack.pop();
        // Descendants request their length before their parent. Wait for
        // the final kerning pair and whitespace trim before measuring.
        let end = block.letters.len();
        if end > start
            && block.breaks == breaks
            && let Some(length) = length(e.get("textLength"), st.size.x, st.em)
            && (0. ..=1e8).contains(&length)
            && self.work.charge((end - start).div_ceil(8))
        {
            block.fits.push(Fit {
                start,
                end,
                length,
                stretch: e.get("lengthAdjust") == "spacingAndGlyphs",
            });
        }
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
            let scale = Matrix(st.em * g.stretch, 0., slant * g.stretch, st.em, 0., 0.);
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
                out.push(
                    Node::fill(path, ink)
                        .at(m * Matrix::translate(st.em * g.stretch * 0.035, 0.) * scale),
                )
            }
        }
        let decoration = st.prop("text-decoration");
        if !st.clip && !matches!(decoration, "" | "none") {
            let (left, right) = extents(chars);
            let y = chars[0].position.y;
            if right > left {
                // Metrics are in ems, relative to the baseline with y up.
                // The font reader supplies defaults for missing metrics.
                let metrics = self.work.fonts.get(chars[0].face).metrics;
                let bar = |(center, thickness): (f32, f32)| (-center - thickness * 0.5, thickness);
                for kind in decoration.split_ascii_whitespace().take(4) {
                    let (off, thickness) = match kind {
                        "underline" => bar(metrics.underline),
                        "overline" => (-metrics.ascent, metrics.underline.1),
                        "line-through" => bar(metrics.strike),
                        _ => continue,
                    };
                    if let Some(track) = run.track {
                        // Keep a small gap on rounded baselines where the
                        // rule cannot be fitted to a single row of pixels.
                        let off = if kind == "underline" && rendering != "geometricPrecision" {
                            off.max(1. / 18.)
                        } else {
                            off
                        };
                        if let Some(line) =
                            block.tracks[track].decoration(chars, run, (off, thickness), self.work)
                        {
                            if outlines {
                                if shape.0.len() + line.0.len() > self.work.verbs {
                                    self.work.warn("SVG text decoration limit");
                                    break;
                                }
                                shape.0.extend(line.0)
                            } else {
                                out.push(Node::fill(self.work.geometry(line)?, ink))
                            }
                        }
                        continue;
                    }
                    if kind == "underline"
                        && !outlines
                        && rendering != "geometricPrecision"
                        && hint_ppem != 0
                    {
                        let line = Path::rect(Rect::new(left, off, right - left, thickness));
                        let mut node = Node::fill(line, ink).at(Matrix(1., 0., 0., st.em, 0., y));
                        node.hint_ppem = hint_ppem;
                        node.hint_underline = true;
                        out.push(node);
                        continue;
                    }
                    let line = Path::rect(Rect::new(
                        left,
                        y + off * st.em,
                        right - left,
                        thickness * st.em,
                    ));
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
        for fit in &block.fits {
            let end = fit.end.min(block.letters.len());
            if fit.start < end {
                fit.apply(&mut block.letters[fit.start..end]);
            }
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

impl Fit {
    // SVG 2 textLength. Apply relative shifts before anchoring, but
    // keep the first character's origin. A previously fitted child
    // contributes its full width and counts as one spacing unit.
    fn apply(&self, chars: &mut [Character]) {
        let last = chars.len() - 1;
        let mut cursor = 0.;
        let (mut lo, mut hi) = (0f32, 0f32);
        let mut fixed = 0.;
        let mut gaps = 0;
        for (i, c) in chars.iter().enumerate() {
            let dx = if i == 0 { 0. } else { c.position.x };
            let width = if i == last { c.width } else { c.advance };
            let origin = cursor + dx;
            cursor = origin + width;
            lo = lo.min(origin).min(cursor);
            hi = hi.max(origin).max(cursor);
            if c.fitted {
                fixed += width + dx;
            }
            gaps += usize::from(i < last && c.gap_after);
        }
        let natural = hi - lo;
        let (ratio, extra) = if self.stretch {
            if natural <= fixed || self.length < fixed {
                return;
            }
            ((self.length - fixed) / (natural - fixed), 0.)
        } else {
            if gaps == 0 {
                return;
            }
            (1., (self.length - natural) / gaps as f32)
        };
        if !ratio.is_finite() || !extra.is_finite() {
            return;
        }
        for (i, c) in chars.iter_mut().enumerate() {
            if i == last {
                c.advance = c.width;
            }
            if !c.fitted {
                c.stretch = ratio;
                c.advance *= ratio;
                c.width *= ratio;
                if i != 0 {
                    c.position.x *= ratio;
                }
            }
            if i < last && c.gap_after {
                c.advance += extra;
            }
            c.fitted = true;
            c.gap_after = i == last;
        }
    }
}

fn extents(chars: &[Character]) -> (f32, f32) {
    chars
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), g| {
            let x = g.position.x;
            let end = x + g.advance;
            (lo.min(x).min(end), hi.max(x).max(end))
        })
}

impl Run<'_> {
    fn joins(&self, track: Option<usize>, em: f32) -> bool {
        self.track == track && self.style.em == em && self.kern
    }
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
            if i > start && (track != previous || g.x.is_some() || g.y.is_some()) {
                self.anchor(start, i);
                start = i;
            }
            if track != previous {
                // Anchor in path coordinates before adding startOffset.
                // Following text starts a fresh chunk at the path end.
                pen = match (previous, track) {
                    (Some(id), None) => self.tracks[id].after(),
                    _ => Point::default(),
                };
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
        let run = &self.runs[chars[0].run];
        let factor = run.anchor;
        if factor == 0. && run.track.is_none() {
            return;
        }
        let (lo, hi) = extents(chars);
        let origin = if run.track.is_some() {
            chars[0].position.x - lo
        } else {
            0.
        };
        let shift = origin - factor * (hi - lo);
        if shift != 0. {
            for c in chars {
                c.position.x += shift;
            }
        }
    }

    fn transform(&self, g: &Character) -> Option<Matrix> {
        let Point { x, y } = g.position;
        let run = &self.runs[g.run];
        let pivot = if let Some(track) = run.track {
            // Letter and word spacing advance the pen, but the tangent
            // belongs at the midpoint of the glyph's own advance.
            let mid = g.width * 0.5;
            let (p, v) = self.tracks[track].at(x + mid, run.anchor)?;
            Matrix(v.x, v.y, -v.y, v.x, p.x, p.y) * Matrix::translate(-mid, y)
        } else {
            Matrix::translate(x, y)
        };
        Some(pivot * Matrix::rotate(g.angle))
    }
}

#[cfg(test)]
mod path_tests;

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
