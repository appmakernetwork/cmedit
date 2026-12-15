//! Turn the placed runs into selectable page glyphs and paths. Decode
//! images for this page only. A picture member is decoded at most once.
use super::{
    layout::Page,
    lines::{Glyph, Op},
    model::*,
    *,
};
use crate::{
    formats::{image, svg},
    vector::{font::Resolver, *},
};
const COMMANDS: usize = 240_000;
struct Painter<'a> {
    nodes: Vec<Node>,
    glyphs: Vec<PageGlyph>,
    paths: HashMap<(usize, usize), Arc<Path>>,
    images: HashMap<usize, Option<Node>>,
    left: usize,
    points: usize,
    steps: usize,
    limited: bool,
    resolve: &'a Resolver<'a>,
    stop: &'a dyn Fn() -> bool,
}
pub fn scene(
    page: &Page,
    total: usize,
    section_total: usize,
    resolve: &Resolver<'_>,
    stop: &dyn Fn() -> bool,
) -> Result<Scene> {
    let bounds = Rect::new(0., 0., page.width, page.height);
    let mut p = Painter {
        nodes: vec![Node::fill(Path::rect(bounds), WHITE)],
        glyphs: vec![],
        paths: HashMap::new(),
        images: HashMap::new(),
        left: 32 * 1024 * 1024,
        points: 2_000_000,
        steps: COMMANDS,
        limited: false,
        resolve,
        stop,
    };
    for item in &page.items {
        if stop() {
            return Err("Cancelled");
        }
        if p.steps == 0 || p.nodes.len() >= COMMANDS || p.points == 0 {
            p.limited = true;
            break;
        }
        let m = item.m;
        match &item.op {
            Op::Text(font, run, select) => p.text(m, font, run, *select),
            Op::Fill(r, color) => p.fill(m, *r, *color),
            Op::Field(k, font) => {
                let text = if *k == Field::SectionPages {
                    section_total
                } else {
                    total
                }
                .to_string();
                p.text(m, font, &font.shape(&text), true)
            }
            Op::Object(o) => p.object(m, o),
            Op::Note(_) => (),
        }
    }
    if stop() {
        return Err("Cancelled");
    }
    let contents = Node::new(Kind::Group(Group {
        children: p.nodes.into(),
        clip: Some(Arc::new([Node::fill(Path::rect(bounds), WHITE)])),
        ..Default::default()
    }));
    let mut s = Scene::new(page.width, page.height, vec![contents]);
    s.glyphs = p.glyphs.into();
    if p.limited {
        s.warnings.push("Partial DOCX page — display limit".into())
    }
    Ok(s)
}
impl Painter<'_> {
    fn fill(&mut self, m: Matrix, r: Rect, color: Pixel) {
        if color[3] > 0 && r.w > 0. && r.h > 0. {
            self.nodes.push(Node::fill(Path::rect(r), color).at(m))
        }
    }
    fn text(&mut self, m: Matrix, font: &Font, glyphs: &[Glyph], select: bool) {
        let fmt = &font.fmt;
        let face = &font.face;
        let em = font.size();
        let m = m * Matrix::translate(0., -font.shift());
        let top = -face.metrics.ascent * em;
        let height = (face.metrics.ascent - face.metrics.descent) * em;
        let width = glyphs.iter().map(|g| g.advance).sum::<f32>();
        self.fill(m, Rect::new(0., top, width, height), fmt.bg);
        let mut x = 0.;
        for glyph in glyphs {
            if self.steps == 0 || self.points == 0 || self.nodes.len() >= COMMANDS || (self.stop)()
            {
                self.limited = true;
                break;
            }
            self.steps -= 1;
            let (ch, size) = font.display(glyph.ch);
            let dx = glyph.advance;
            if !matches!(ch, '\u{ad}' | '\u{200b}' | '\u{feff}' | '\u{2060}') && !ch.is_control() {
                if select && self.glyphs.len() < 200_000 {
                    let text = if fmt.caps { ch } else { glyph.ch };
                    self.glyphs.push(
                        PageGlyph {
                            axis: Point::new(1., 0.),
                            bounds: Rect::new(x, top, dx.max(0.1), height),
                            style: fmt.style,
                            text: text.to_string().into(),
                        }
                        .at(m),
                    );
                }
                if !ch.is_whitespace() {
                    let gid = face.glyph(ch).unwrap_or(0);
                    let key = (Arc::as_ptr(face) as usize, gid);
                    let path = self
                        .paths
                        .entry(key)
                        .or_insert_with(|| {
                            let path = face.path(gid);
                            self.points = self.points.saturating_sub(path.0.len());
                            Arc::new(path)
                        })
                        .clone();
                    if !path.0.is_empty() {
                        let shear = if fmt.style.italic && !face.italic {
                            -0.21
                        } else {
                            0.
                        };
                        let t = m * Matrix(size * fmt.scale, 0., shear * size, size, x, 0.);
                        self.nodes.push(
                            Node::fill(path.clone(), fmt.color)
                                .glyph(face.clone(), gid)
                                .at(t),
                        );
                        if fmt.style.bold && !face.bold {
                            self.nodes.push(Node::stroke(path, fmt.color, 0.025).at(t))
                        }
                    }
                }
            }
            x += dx;
        }
        let mut rule = |(pos, thickness): (f32, f32)| {
            self.fill(
                m,
                Rect::new(0., -pos * em, width, (thickness * em).max(0.35)),
                fmt.color,
            )
        };
        if fmt.style.underline {
            rule(face.metrics.underline)
        }
        if fmt.style.strike {
            rule(face.metrics.strike)
        }
    }
    fn decode(&mut self, bytes: &[u8], is_svg: bool) -> Option<Node> {
        if self.images.len() >= 128 || self.left == 0 {
            return None;
        }
        let id = bytes.as_ptr() as usize;
        if let Some(hit) = self.images.get(&id) {
            return hit.clone();
        }
        let result = (|| {
            let unit = Rect::new(0., 0., 1., 1.);
            if is_svg {
                let text = svg::decode(bytes).ok()?;
                let s = svg::parse_with_fonts(&text, &|_| None, self.resolve, self.stop).ok()?;
                self.left = self.left.checked_sub(s.retained_bytes().div_ceil(4))?;
                let t = s.view_box().fit(unit, "none");
                Some(Node::group(s.nodes).at(t))
            } else {
                let budget = self.left.min(8 * 1024 * 1024);
                let img = if let Some(full) = image::jpeg_dimensions(bytes) {
                    let den = [1, 2, 4, 8].into_iter().find(|&d| {
                        d >= image::jpeg_fit_scale(full)
                            && full.0.div_ceil(d) * full.1.div_ceil(d) <= budget
                    })?;
                    image::jpeg_stored(bytes, den, self.stop).ok()?
                } else {
                    image::read(bytes).ok()?
                };
                if img.pixels.len() > budget {
                    return None;
                }
                self.left = self.left.checked_sub(img.pixels.len())?;
                Some(Node::image(img.into(), unit))
            }
        })();
        self.images.insert(id, result.clone());
        result
    }
    fn object(&mut self, m: Matrix, o: &Object) {
        let area = Rect::new(0., 0., o.w, o.h);
        let m = m * Matrix::rotate(o.rotate).around(Point::new(o.w / 2., o.h / 2.));
        let mut missing = false;
        match &o.graphic {
            Graphic::Equation(_) => (), // Composed runs and paths live in boxes.
            Graphic::Shape(nodes) => {
                self.steps = self.steps.saturating_sub(nodes.len());
                self.nodes.push(Node::group(nodes.clone()).at(m))
            }
            Graphic::Image {
                data,
                svg,
                crop: [l, t, r, b],
                opacity,
            } => {
                if let Some(img) = self.decode(data, *svg) {
                    let crop = Rect::new(*l, *t, (1. - l - r).max(0.001), (1. - t - b).max(0.001));
                    let scaled = img.at(crop.fit(area, "none"));
                    let clip = Node::fill(Path::rect(area), WHITE);
                    self.nodes.push(
                        Node::new(Kind::Group(Group {
                            children: Arc::new([scaled]),
                            clip: Some(Arc::new([clip])),
                            ..Default::default()
                        }))
                        .at(m)
                        .alpha(*opacity),
                    )
                } else {
                    missing = true
                }
            }
            Graphic::Placeholder => missing = true,
        }
        for item in &o.boxes {
            if self.steps == 0 || self.nodes.len() >= COMMANDS || (self.stop)() {
                self.limited = true;
                return;
            }
            let t = m * item.m;
            match &item.op {
                Op::Text(font, run, select) => self.text(t, font, run, *select),
                Op::Fill(r, c) => self.fill(t, *r, *c),
                Op::Object(o) => self.object(t, o),
                _ => (),
            }
        }
        if missing {
            self.fill(m, area, [238, 241, 244, 255]);
            self.nodes
                .push(Node::stroke(Path::rect(area), [124, 132, 142, 255], 0.8).at(m));
            for (a, b) in [(0, 2), (1, 3)] {
                self.nodes.push(
                    Node::stroke(
                        Path::polygon(&[area.corners()[a], area.corners()[b]], false),
                        [168, 175, 182, 255],
                        0.6,
                    )
                    .at(m),
                )
            }
        }
        for label in &o.labels {
            let font = &label.font;
            let rect = label.rect;
            let glyphs = font.shape(&label.text);
            let mut y = rect.y + font.size() * font.face.metrics.ascent;
            let mut start = 0;
            while start < glyphs.len() && y < rect.bottom() + 0.5 {
                let mut end = start;
                let mut width = 0.;
                let mut last = None;
                while end < glyphs.len() {
                    let g = glyphs[end];
                    if g.ch == '\n' {
                        end += 1;
                        break;
                    }
                    if g.advance + width > rect.w && end > start {
                        if let Some((i, w)) = last {
                            end = i;
                            width = w
                        }
                        break;
                    }
                    width += g.advance;
                    end += 1;
                    if g.ch == ' ' {
                        last = Some((end, width))
                    }
                }
                let x = rect.x
                    + match label.align {
                        Align::Right => rect.w - width,
                        Align::Center => (rect.w - width) * 0.5,
                        _ => 0.,
                    };
                self.text(
                    m * Matrix::translate(x, y),
                    font,
                    &glyphs[start..end],
                    false,
                );
                start = end;
                y += font.size() * 1.16;
            }
        }
    }
}
