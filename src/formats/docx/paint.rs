//! Turn the placed runs into selectable page glyphs and paths. Decode
//! images for this page only. A picture member is decoded at most once.
use super::{
    layout::Page,
    lines::{Glyph, Op, TextRole, grid, pt, quant},
    model::*,
    *,
};
use crate::{
    formats::{image, svg},
    vector::{font::Resolver, *},
};
pub(super) const PAGE_PIXELS: usize = 32_000_000;
pub(super) const IMAGE_PIXELS: usize = 8_000_000;

const COMMANDS: usize = 240_000;
pub(super) enum RasterPlan {
    Native,
    Jpeg(usize),
    Reduce(usize),
}
pub(super) fn header(b: &[u8]) -> Option<(usize, usize)> {
    if let Some(data) = b.strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        let dims = data.get(..8)?;
        return Some((
            u32::from_be_bytes(dims[..4].try_into().ok()?) as usize,
            u32::from_be_bytes(dims[4..].try_into().ok()?) as usize,
        ));
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return Some((
            u16::from_le_bytes(b.get(6..8)?.try_into().ok()?) as usize,
            u16::from_le_bytes(b.get(8..10)?.try_into().ok()?) as usize,
        ));
    }
    if b.starts_with(b"BM") {
        return Some((
            u32::from_le_bytes(b.get(18..22)?.try_into().ok()?) as usize,
            i32::from_le_bytes(b.get(22..26)?.try_into().ok()?).unsigned_abs() as usize,
        ));
    }
    image::jpeg_dimensions(b)
}
// Use ceil dimensions for the actual storage, including partial edge boxes.
fn reduction((w, h): (usize, usize), budget: usize) -> Option<usize> {
    if !image::fits_pixels(PAGE_PIXELS, w, h) {
        return None;
    }
    (1..=16).find(|&k| image::fits_pixels(budget, w.div_ceil(k), h.div_ceil(k)))
}
pub(super) fn raster_plan(bytes: &[u8], budget: usize) -> Option<RasterPlan> {
    let Some(full) = header(bytes) else {
        return Some(RasterPlan::Native);
    };
    if !bytes.starts_with(b"\xff\xd8") {
        return match reduction(full, budget)? {
            1 => Some(RasterPlan::Native),
            k => Some(RasterPlan::Reduce(k)),
        };
    }
    [1, 2, 4, 8]
        .into_iter()
        .find(|&d| {
            d >= image::jpeg_fit_scale(full)
                && image::fits_pixels(budget, full.0.div_ceil(d), full.1.div_ceil(d))
        })
        .map(RasterPlan::Jpeg)
}

struct Painter<'a, 'b> {
    nodes: Vec<Node>,
    glyphs: Vec<PageGlyph>,
    paths: HashMap<(usize, usize), Arc<Path>>,
    images: HashMap<usize, Option<Node>>,
    left: usize,
    points: usize,
    steps: usize,
    limited: bool,
    missing_image: bool,
    missing_glyph: bool,
    drawing_notes: Vec<&'static str>,
    resolve: &'a Resolver<'a>,
    stop: &'a dyn Fn() -> bool,
    record: Option<&'b mut dyn FnMut(Placement)>,
}
pub fn scene(
    page: &Page,
    counts: Option<(usize, usize)>,
    resolve: &Resolver<'_>,
    stop: &dyn Fn() -> bool,
    record: Option<&mut dyn FnMut(Placement)>,
) -> Result<Scene> {
    let bounds = Rect::new(0., 0., page.width, page.height);
    let mut p = Painter {
        nodes: vec![Node::fill(Path::rect(bounds), page.paper)],
        glyphs: vec![],
        paths: HashMap::new(),
        images: HashMap::new(),
        left: PAGE_PIXELS,
        points: 2_000_000,
        steps: COMMANDS,
        limited: false,
        missing_image: false,
        missing_glyph: false,
        drawing_notes: vec![],
        resolve,
        stop,
        record,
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
            Op::Rule(a, b, border) => p.rule(m, *a, *b, *border),
            Op::Field(k, font, band, width) => {
                let text = counts.map_or_else(
                    || "…".to_owned(),
                    |(total, section)| {
                        let n = if k.kind == FieldKind::SectionPages {
                            section
                        } else {
                            total
                        };
                        k.format.display(n, "decimal")
                    },
                );
                p.text(m, font, &font.shape(&text), TextRole::Field(*band, *width))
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
    for &note in page.warnings.iter().chain(&p.drawing_notes) {
        s.warnings.push(note.into());
    }
    if p.missing_glyph {
        s.warnings
            .push("some characters have no glyph in an installed font".into())
    }
    if p.missing_image {
        s.warnings
            .push("A picture on this page could not be decoded".into())
    }
    if p.limited {
        s.warnings.push("Partial DOCX page — display limit".into())
    }
    Ok(s)
}
pub(super) fn visible(ch: char) -> bool {
    !matches!(
        ch,
        '\u{ad}' | '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}' | '\u{2060}'
    ) && !ch.is_control()
}
pub(super) fn decoration_metric(font: &Font, (pos, thickness): (f32, f32)) -> (f32, f32) {
    if font.fmt.size <= 0. {
        return (0., 1. / 1280.);
    }
    (
        -quant(pos * font.size()),
        quant(thickness * font.size()).max(0.25),
    )
}
impl Painter<'_, '_> {
    fn rule(&mut self, m: Matrix, a: Point, b: Point, border: Border) {
        if a == b || border.width <= 0. {
            return;
        }
        let w = border.width.max(0.25);
        let normal = (b - a).unit().normal() * w;
        let (offsets, pattern): (&[f32], &[f32]) = match border.style {
            BorderStyle::Double => (&[-1., 1.], &[]),
            BorderStyle::Triple => (&[-2., 0., 2.], &[]),
            BorderStyle::Dotted => (&[0.], &[1., 1.]),
            BorderStyle::Dashed => (&[0.], &[6., 4.]),
            BorderStyle::DotDash => (&[0.], &[3., 1., 1., 1.]),
            BorderStyle::DotDotDash => (&[0.], &[3., 1., 1., 1., 1., 1.]),
            _ => (&[0.], &[]),
        };
        let mut pen = Pen {
            width: w,
            adjust: true,
            ..Pen::default()
        };
        if !pattern.is_empty() {
            pen.dash = pattern.iter().map(|v| v * w).collect();
        }
        let pen = Arc::new(pen);
        for &off in offsets {
            if self.nodes.len() >= COMMANDS {
                self.limited = true;
                return;
            }
            let d = normal * off;
            let path = Path::polygon(&[a + d, b + d], false);
            self.nodes
                .push(Node::new(Kind::Stroke(path.into(), border.color.into(), pen.clone())).at(m))
        }
    }
    fn fill(&mut self, m: Matrix, r: Rect, color: Pixel) {
        if color[3] > 0 && r.w > 0. && r.h > 0. {
            self.nodes.push(Node::fill(Path::rect(r), color).at(m))
        }
    }
    fn text(&mut self, origin: Matrix, font: &Font, glyphs: &[Glyph], role: TextRole) {
        let fmt = &font.fmt;
        let face = &font.face;
        let m = origin * Matrix::translate(0., -font.shift());
        let width = pt(glyphs.iter().map(Glyph::units).sum());
        if fmt.bg[3] != 0 {
            let [ascent, descent, _] = font.ink_metrics();
            self.fill(
                m,
                Rect::new(0., font.shift() - ascent, width, ascent + descent),
                fmt.bg,
            );
        }
        let field = if let TextRole::Field(_, reserved) = role {
            Some(grid(reserved) / glyphs.len().max(1) as i64)
        } else {
            None
        };
        let mut at = 0;
        for (i, (glyph, (start_index, source_len))) in
            glyphs.iter().zip(Glyph::source_spans(glyphs)).enumerate()
        {
            if self.steps == 0 || self.points == 0 || self.nodes.len() >= COMMANDS || (self.stop)()
            {
                self.limited = true;
                break;
            }
            self.steps -= 1;
            let (ch, size) = font.display(glyph.ch);
            let dx = glyph.width();
            let x = pt(at);
            at += glyph.units();
            if visible(ch) {
                if let TextRole::Body(band) | TextRole::Field(band, _) | TextRole::Leader(band) =
                    role
                {
                    // Justification moves the next glyph, not the ink or
                    // selection of this one. Resolve natural advances only
                    // where needed, without storing a second width per glyph.
                    let natural = if matches!(role, TextRole::Body(_))
                        && (band.adjusted == Some(Align::Distribute)
                            || band.adjusted == Some(Align::Justify) && ch == ' ')
                    {
                        pt(font.advance(glyph.ch, glyphs.get(i + 1).map(|g| g.ch)))
                    } else {
                        dx
                    };
                    let (start, advance) =
                        field.map_or((x, natural), |stride| (pt(i as i64 * stride), pt(stride)));
                    let bounds = Rect::new(start, -band.baseline, advance, band.height).map(origin);
                    let axis = Point::new(origin.0, origin.1);
                    let text = if fmt.caps { ch } else { glyph.ch };
                    if let Some(record) = &mut self.record {
                        record(Placement {
                            ch: text,
                            axis,
                            size,
                            font_box: Rect::new(
                                x,
                                -face.metrics.ascent * size,
                                natural,
                                (face.metrics.ascent - face.metrics.descent) * size,
                            )
                            .map(m),
                            line_box: bounds,
                        });
                    }
                    if source_len > 0
                        && !matches!(role, TextRole::Leader(_))
                        && self.glyphs.len() < 200_000
                    {
                        // Keep scripts and footnote marks with their source
                        // line regardless of the vertical shift of their ink.
                        let base = origin.map(Point::new(start, 0.));
                        let size = if field.is_some() {
                            0.8 * band.height
                        } else {
                            size
                        };
                        self.glyphs.push(PageGlyph {
                            axis: axis * size,
                            baseline: if axis.x.abs() >= axis.y.abs() {
                                base.y
                            } else {
                                base.x
                            },
                            bounds,
                            style: fmt.style,
                            text: if source_len > 1 {
                                glyphs[start_index..start_index + source_len]
                                    .iter()
                                    .map(|g| g.ch)
                                    .collect::<String>()
                                    .into()
                            } else {
                                let source = if fmt.caps && glyph.ch.to_uppercase().nth(1).is_some()
                                {
                                    glyph.ch
                                } else {
                                    text
                                };
                                PageGlyph::label(source.encode_utf8(&mut [0; 4]))
                            },
                        });
                    }
                }
                let mut letters = font.letters(glyph.ch).peekable();
                let mut pen = x;
                while let Some(ch) = letters.next() {
                    let x = pen;
                    if let Some(&next) = letters.peek() {
                        pen += pt(font.letter_advance(ch, size, Some((next, size))));
                    }
                    if ch.is_whitespace() {
                        continue;
                    }
                    let gid = face.glyph(ch).unwrap_or(0);
                    self.missing_glyph |= gid == 0;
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
        }
        if width > 0. && (fmt.style.underline || fmt.style.strike) && !self.limited {
            self.decoration(m, font, width);
        }
    }
    fn decoration(&mut self, m: Matrix, font: &Font, width: f32) {
        let f = &font.fmt;
        let metric = |m| decoration_metric(font, m);
        let bar = |y: f32, t: f32| Rect::new(0., y - t * 0.5, width, t);
        if f.style.underline {
            let color = f.underline_color.unwrap_or(f.color);
            let (y, t) = metric(font.face.metrics.underline);
            match f.underline {
                Underline::Single => self.fill(m, bar(y, t), color),
                Underline::Double => {
                    self.fill(m, bar(y - t, t), color);
                    self.fill(m, bar(y + t, t), color);
                }
                Underline::Thick => self.fill(m, bar(y, 2. * t), color),
                kind => {
                    let mut pen = Pen {
                        width: t,
                        ..Default::default()
                    };
                    let mut path = Path::default();
                    if kind == Underline::Wave {
                        pen.join = Join::Round;
                        let n = ((width / (3. * t).max(1.)) as usize).clamp(1, 4000);
                        if n > self.points {
                            self.limited = true;
                            return;
                        }
                        self.points -= n;
                        path.mov(Point::new(0., y - t));
                        for i in 1..=n {
                            path.line(Point::new(
                                i as f32 * width / n as f32,
                                if i % 2 == 0 { y - t } else { y + t },
                            ));
                        }
                    } else {
                        let dash: &[f32] = match kind {
                            Underline::Dotted => &[1., 1.],
                            Underline::Dash => &[4., 2.],
                            Underline::DotDash => &[4., 2., 1., 2.],
                            _ => &[4., 2., 1., 2., 1., 2.],
                        };
                        pen.dash = dash.iter().map(|d| d * t).collect();
                        path.mov(Point::new(0., y));
                        path.line(Point::new(width, y));
                    }
                    self.nodes.push(
                        Node::new(Kind::Stroke(path.into(), color.into(), Arc::new(pen))).at(m),
                    );
                }
            }
        }
        if f.style.strike {
            let (y, t) = metric(font.face.metrics.strike);
            if f.double_strike {
                self.fill(m, bar(y - t, t), f.color);
                self.fill(m, bar(y + t, t), f.color);
            } else {
                self.fill(m, bar(y, t), f.color);
            }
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
                let text = svg::decode_checked(bytes, self.stop).ok()?;
                let s = svg::parse_with_fonts(&text, &|_| None, self.resolve, self.stop).ok()?;
                self.left = self.left.checked_sub(s.retained_bytes().div_ceil(4))?;
                let t = s.view_box().fit(unit, "none");
                Some(Node::group(s.nodes).at(t))
            } else {
                let budget = self.left.min(IMAGE_PIXELS);
                let img = match raster_plan(bytes, budget)? {
                    RasterPlan::Jpeg(den) => image::jpeg_stored(bytes, den, self.stop).ok()?,
                    RasterPlan::Reduce(k) => image::read(bytes).ok()?.reduced(k, self.stop)?,
                    RasterPlan::Native => {
                        let img = image::read(bytes).ok()?;
                        match reduction((img.width, img.height), budget)? {
                            1 => img,
                            k => img.reduced(k, self.stop)?,
                        }
                    }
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
        if (o.w <= 0. || o.h <= 0.)
            && !matches!(o.graphic, Graphic::Shape(_) | Graphic::Composite(..))
        {
            return;
        }
        let area = Rect::new(0., 0., o.w, o.h);
        let m = m * Matrix::rotate(o.rotate as f32).around(Point::new(o.w / 2., o.h / 2.));
        let mut missing = false;
        match &o.graphic {
            Graphic::WordArt { truncated } => {
                if *truncated && !self.drawing_notes.contains(&vml::CUT) {
                    self.drawing_notes.push(vml::CUT);
                }
            }
            Graphic::Equation(_) => (), // Composed runs and paths live in boxes.
            Graphic::Chart(chart) => {
                for &note in &chart.warnings {
                    if self.drawing_notes.len() < 24 && !self.drawing_notes.contains(&note) {
                        self.drawing_notes.push(note);
                    }
                }
                // Keep chart labels out of prose selections and clip both
                // their ink and the plot to the drawing's allocated box.
                let start = self.nodes.len();
                if self.steps < chart.commands() || (self.stop)() {
                    self.limited = true;
                    return;
                }
                self.steps -= chart.commands();
                let mut from = 0;
                for label in &chart.labels {
                    if self.limited || (self.stop)() {
                        self.limited = true;
                        return;
                    }
                    let end = label.after.clamp(from, chart.nodes.len());
                    self.nodes.extend_from_slice(&chart.nodes[from..end]);
                    from = end;
                    self.text(label.origin, &label.font, &label.glyphs, TextRole::Drawing);
                }
                self.nodes.extend_from_slice(&chart.nodes[from..]);
                let children = self.nodes.split_off(start);
                self.nodes.push(
                    Node::new(Kind::Group(Group {
                        children: children.into(),
                        clip: Some(Arc::new([Node::fill(Path::rect(area), WHITE)])),
                        ..Default::default()
                    }))
                    .at(m),
                );
            }
            Graphic::Shape(nodes) => {
                self.steps = self.steps.saturating_sub(nodes.len());
                self.nodes.push(Node::group(nodes.clone()).at(m))
            }
            Graphic::Composite(nodes, pictures) => {
                if self.steps < nodes.len() + pictures.len() {
                    self.limited = true;
                    return;
                }
                self.steps -= nodes.len() + pictures.len();
                let mut group = Vec::with_capacity(nodes.len() + pictures.len());
                let mut start = 0;
                for picture in pictures.iter() {
                    if (self.stop)() {
                        self.limited = true;
                        return;
                    }
                    group.extend_from_slice(&nodes[start..picture.after]);
                    start = picture.after;
                    let ImagePart {
                        data,
                        svg,
                        opacity,
                        crop: [l, t, r, b],
                    } = &picture.image;
                    if let Some(image) = self.decode(data, *svg) {
                        let crop =
                            Rect::new(*l, *t, (1. - l - r).max(0.001), (1. - t - b).max(0.001));
                        group.push(
                            Node::new(Kind::Group(Group {
                                children: Arc::new([image.at(crop.fit(picture.area, "none"))]),
                                clip: Some(Arc::new([Node::fill(picture.mask.clone(), WHITE)])),
                                ..Default::default()
                            }))
                            .at(picture.transform)
                            .alpha(*opacity),
                        );
                    } else {
                        self.missing_image = true;
                        group.push(
                            Node::fill(picture.mask.clone(), [238, 241, 244, 255])
                                .at(picture.transform),
                        );
                    }
                }
                group.extend_from_slice(&nodes[start..]);
                self.nodes.push(Node::group(group).at(m));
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
                    self.missing_image = true;
                    missing = true
                }
            }
            Graphic::Placeholder => missing = true,
        }
        let frame_start = self.nodes.len();
        for item in &o.boxes {
            if self.steps == 0 || self.nodes.len() >= COMMANDS || (self.stop)() {
                self.limited = true;
                return;
            }
            let t = m * item.m;
            match &item.op {
                Op::Text(font, run, select) => self.text(t, font, run, *select),
                Op::Fill(r, c) => self.fill(t, *r, *c),
                Op::Rule(a, b, border) => self.rule(t, *a, *b, *border),
                Op::Object(o) => self.object(t, o),
                _ => (),
            }
        }
        if matches!(o.graphic, Graphic::Shape(_) | Graphic::Composite(..)) && !o.boxes.is_empty() {
            let children = self.nodes.split_off(frame_start);
            self.nodes.push(Node::new(Kind::Group(Group {
                children: children.into(),
                clip: Some(Arc::new([Node::fill(Path::rect(area), WHITE).at(m)])),
                ..Default::default()
            })));
        }
        if missing {
            self.fill(m, area, [238, 241, 244, 255]);
            self.nodes
                .push(Node::stroke(Path::rect(area), [124, 132, 142, 255], 0.8).at(m));
        }
    }
}
