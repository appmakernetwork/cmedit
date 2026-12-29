use super::*;

/// An indirect object may inherit different resources and paint values at
/// different call sites. Cache only the cases with an unambiguous key.
#[derive(Clone, Hash, Eq, PartialEq)]
pub(super) struct CacheKey {
    id: usize,
    resources: usize,
    fill: Pixel,
    stroke: Pixel,
    width: u32,
    miter: u32,
    cap: u8,
    join: u8,
    adjust: bool,
    stencil: bool,
    font: usize,
    size: u32,
    mode: u8,
    text: [u32; 5],
    opacities: [u32; 2],
    blend: u8,
}
#[derive(Clone)]
pub(super) struct Cached {
    pub node: Node,
    pub glyphs: Arc<[text::Span]>,
    cost: usize,
    letters: usize,
    // Reuse vector-only forms at any scale. A form that retained reduced
    // images or selected interpolation must see the same linear transform.
    has_images: bool,
    axes: Option<[f32; 4]>,
}
impl Engine<'_> {
    pub(super) fn is_hidden(&self, ref_: &Value) -> bool {
        let off = |v: &Value| v.id().is_some_and(|n| self.file.hidden.contains(&n));
        if off(ref_) {
            return true;
        }
        let d = self.file.resolve(ref_);
        if d.get("Type").name() != "OCMD" {
            return false;
        }
        let group = d.get("OCGs");
        let entries = if self.file.resolve(group).array().is_empty() {
            std::slice::from_ref(group)
        } else {
            self.file.resolve(group).array()
        };
        // OCMD membership policies inspect one bounded level of OCGs.
        if entries.len() > 1024 {
            return true;
        }
        match d.get("P").name() {
            "AllOn" => entries.iter().any(off),
            "AllOff" => !entries.iter().all(off),
            "AnyOff" => !entries.iter().any(off),
            _ => entries.iter().all(off),
        }
    }
    pub(super) fn subscene(
        &mut self,
        id: usize,
        resources: &Value,
        mut gs: State,
        stencil: bool,
        to_scene: Option<Matrix>,
    ) -> Option<Cached> {
        let file = self.file;
        if self.depth.len() >= MAX_DEPTH || self.depth.contains(&id) {
            self.warn("Recursive PDF content skipped");
            return None;
        }
        if self.exhausted() || (self.stop)() {
            return None;
        }
        let obj = file.lookup(id);
        let resources = match file.field(obj, "Resources") {
            Value::Null => resources,
            value => value,
        };
        let group = file.field(obj, "Group");
        let transparent = group.get("S").name() == "Transparency";
        if transparent {
            gs.fill.alpha = 1.;
            gs.stroke.alpha = 1.;
            gs.blend = Blend::Normal;
            gs.mask = None
        }
        gs.m = Matrix::ID;
        let key = (|| {
            if !gs.pen.dash.is_empty() || gs.mask.is_some() {
                return None;
            }
            let resources = match resources {
                Value::Dict(d) => Arc::as_ptr(d) as usize,
                _ => 0,
            };
            Some(CacheKey {
                id,
                resources,
                fill: gs.fill.color()?,
                stroke: gs.stroke.color()?,
                width: gs.pen.width.to_bits(),
                miter: gs.pen.miter.to_bits(),
                cap: gs.pen.cap as u8,
                join: gs.pen.join as u8,
                adjust: gs.pen.adjust,
                stencil,
                font: gs.font.as_ref().map_or(0, |f| Arc::as_ptr(f) as usize),
                size: gs.size.to_bits(),
                mode: gs.mode,
                text: [gs.rise, gs.horiz, gs.leading, gs.tracking, gs.word].map(f32::to_bits),
                opacities: [gs.fill.alpha.to_bits(), gs.stroke.alpha.to_bits()],
                blend: gs.blend as u8,
            })
        })();
        let axes = to_scene.map(|m| [m.0, m.1, m.2, m.3]);
        if let Some(k) = &key
            && let Some(hit) = self.forms.get(k)
            && (!hit.has_images || hit.axes == axes)
        {
            self.image_uses += usize::from(hit.has_images);
            if !self.extracting {
                self.commands = self.commands.saturating_sub(hit.cost);
            }
            self.letters = self.letters.saturating_sub(hit.letters);
            return (!self.exhausted()).then(|| hit.clone());
        }
        let data = file.stream(id, &mut self.streams).ok()?;
        let bbox = file.field(obj, "BBox").rect();
        let mut f = Frame::new(
            resources.clone(),
            gs,
            bbox.unwrap_or(Rect::new(-10000., -10000., 20000., 20000.)),
        );
        f.stencil = stencil;
        f.to_scene = to_scene;
        let image_uses = self.image_uses;
        self.depth.push(id);
        let before = self.commands;
        let letters = self.letters;
        self.commands -= 1;
        self.interpret(&mut f, &data, &mut vec![]);
        self.depth.pop();
        f.unclip(0);
        if self.exhausted() {
            return None;
        }
        let node = Node::new(Kind::Group(Group {
            children: f.nodes.into(),
            clip: bbox.map(|area| vec![Node::fill(Path::rect(area), WHITE)].into()),
            backdrop: transparent && !group.get("I").flag(),
            knockout: group.get("K").flag(),
            ..Group::default()
        }));
        let cached = Cached {
            cost: (before - self.commands).max(1),
            letters: letters - self.letters,
            has_images: image_uses != self.image_uses,
            axes,
            node,
            glyphs: f.glyphs.into(),
        };
        if self.forms.len() < 2048
            && let Some(key) = key
        {
            self.forms.insert(key, cached.clone());
        }
        Some(cached)
    }
    fn place_form(&mut self, f: &mut Frame, id: usize, m: Matrix) {
        let obj = self.file.lookup(id);
        let transparent = self.file.field(obj, "Group").get("S").name() == "Transparency";
        if let Some(c) = self.subscene(
            id,
            &f.resources,
            f.gs.clone(),
            f.stencil,
            f.to_scene.map(|s| s * m),
        ) {
            f.glyphs.extend(c.glyphs.iter().cloned().map(|g| g.at(m)));
            if self.extracting {
                return;
            }
            let node = c.node.at(m);
            if transparent {
                f.push(node, f.gs.fill.alpha)
            } else {
                f.nodes.push(node)
            }
        }
    }
    pub(super) fn form(&mut self, f: &mut Frame, id: usize) {
        let m = f.gs.m * self.file.field(self.file.lookup(id), "Matrix").matrix();
        self.place_form(f, id, m)
    }
    pub(super) fn graphics_state(&mut self, f: &mut Frame, name: &str) {
        let file = self.file;
        let d = file.resolve(self.resource(f, "ExtGState", name)).clone();
        let gs = &mut f.gs;
        let num = |k| file.field(&d, k).num();
        if let Some(a) = num("ca") {
            gs.fill.alpha = a.clamp(0., 1.)
        }
        if let Some(a) = num("CA") {
            gs.stroke.alpha = a.clamp(0., 1.)
        }
        if let Some(w) = num("LW") {
            gs.pen.width = w.abs()
        }
        if let Value::Bool(adjust) = file.field(&d, "SA") {
            gs.pen.adjust = *adjust;
        }
        if let Some(n) = num("ML") {
            gs.pen.miter = n.max(1.)
        }
        if let Some(n) = num("LC") {
            gs.set_cap(n)
        }
        if let Some(n) = num("LJ") {
            gs.set_join(n)
        }
        if let [array, offset, ..] = file.field(&d, "D").array() {
            gs.dashes(array, offset)
        }
        let blend = file.field(&d, "BM");
        if !matches!(blend, Value::Null) {
            gs.blend = if matches!(blend, Value::Array(_)) {
                blend
                    .array()
                    .iter()
                    .find_map(|m| {
                        let b = crate::formats::svg::blend(m.name());
                        (b != Blend::Normal || m.name() == "Normal").then_some(b)
                    })
                    .unwrap_or_default()
            } else {
                crate::formats::svg::blend(blend.name())
            }
        }
        let sm = file.field(&d, "SMask");
        if sm.name() == "None" {
            gs.mask = None
        } else if let Some(id) = sm.get("G").id() {
            let form = file.lookup(id);
            let m = gs.m * file.field(form, "Matrix").matrix();
            let mask = self.subscene(
                id,
                &f.resources,
                State::default(),
                false,
                f.to_scene.map(|s| s * m),
            );
            if let Some(mask) = mask {
                let mut nodes = vec![];
                let bc = file.field(sm, "BC");
                if !bc.array().is_empty()
                    && let Some(r) = file.field(form, "BBox").rect()
                {
                    let values: Vec<_> = bc.array().iter().take(4).filter_map(Value::num).collect();
                    nodes.push(Node::fill(Path::rect(r), Space::device(&values)).at(m));
                }
                nodes.push(mask.node.at(m));
                gs.mask = Some((nodes.into(), sm.get("S").name() == "Luminosity"))
            }
        }
    }
    pub(super) fn annotations(&mut self, f: &mut Frame, page: &Value) {
        let file = self.file;
        let saved = std::mem::take(&mut f.gs);
        for r in file.field(page, "Annots").array().iter().take(4096) {
            if self.exhausted() || (self.stop)() {
                break;
            }
            let d = file.resolve(r);
            let flags = file.field(d, "F").int().unwrap_or_default();
            if flags & (1 | 2 | 32) != 0 || self.is_hidden(d.get("OC")) {
                continue;
            }
            let Some(rect) = file.field(d, "Rect").rect() else {
                continue;
            };
            let ap = file.field(d, "AP").get("N");
            let mut appearance = ap.id().filter(|&i| file.raw(i).is_some());
            if appearance.is_none() {
                appearance = file.resolve(ap).get(file.field(d, "AS").name()).id()
            }
            if let Some(id) = appearance {
                let obj = file.lookup(id);
                let m = file.field(obj, "Matrix").matrix();
                if let Some(b) = file.field(obj, "BBox").rect() {
                    let a = b.map(m);
                    if a.w > 0. && a.h > 0. {
                        self.place_form(f, id, a.fit(rect, "none") * m)
                    }
                }
                continue;
            }
            if !matches!(ap, Value::Null) {
                continue;
            }
            let border = file.field(d, "Border");
            let width = file
                .field(d, "BS")
                .get("W")
                .num()
                .or_else(|| border.at(2).num())
                .unwrap_or(1.);
            let paint = |key| {
                Space::device(
                    &file
                        .field(d, key)
                        .array()
                        .iter()
                        .take(4)
                        .filter_map(Value::num)
                        .collect::<Vec<_>>(),
                )
            };
            let color = paint("C");
            let alpha = d.get("CA").num().unwrap_or(1.);
            let subtype = d.get("Subtype").name();
            let shape = match subtype {
                "Link" | "Square" => Path::rect(rect.pad(-width * 0.5)),
                "Circle" => Path::ellipse(
                    Point::new(rect.x + rect.w / 2., rect.y + rect.h / 2.),
                    (rect.w - width) / 2.,
                    (rect.h - width) / 2.,
                ),
                "Line" => {
                    let Some([x, y, a, b]) = file.field(d, "L").nums() else {
                        continue;
                    };
                    Path::polygon(&[Point::new(x, y), Point::new(a, b)], false)
                }
                "Ink" => {
                    let mut p = Path::default();
                    for line in file.field(d, "InkList").array().iter().take(256) {
                        for (i, pair) in line
                            .array()
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .take(4096)
                            .enumerate()
                        {
                            let pt = Point::new(
                                pair[0].num().unwrap_or(0.),
                                pair[1].num().unwrap_or(0.),
                            );
                            if i == 0 { p.mov(pt) } else { p.line(pt) }
                        }
                    }
                    p
                }
                "Underline" | "StrikeOut" | "Highlight" | "Squiggly" => {
                    for pts in file
                        .field(d, "QuadPoints")
                        .array()
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .take(4096)
                    {
                        let pair = |i: usize| {
                            Point::new(pts[i].num().unwrap_or(0.), pts[i + 1].num().unwrap_or(0.))
                        };
                        if subtype == "Highlight" {
                            let mut node = Node::fill(
                                Path::polygon(&[pair(0), pair(2), pair(6), pair(4)], true),
                                color,
                            )
                            .alpha(alpha * 0.5);
                            node.blend = Blend::Multiply;
                            f.nodes.push(node)
                        } else {
                            let k = if subtype == "StrikeOut" { 0.5 } else { 0. };
                            let a = pair(4).lerp(pair(0), k);
                            let b = pair(6).lerp(pair(2), k);
                            f.nodes.push(
                                Node::stroke(Path::polygon(&[a, b], false), color, width.max(0.5))
                                    .alpha(alpha),
                            )
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            self.points = self.points.saturating_sub(shape.0.len());
            let path = Arc::new(shape);
            if !d.get("IC").array().is_empty() {
                f.nodes
                    .push(Node::fill(path.clone(), paint("IC")).alpha(alpha))
            }
            if width > 0. {
                f.nodes.push(Node::stroke(path, color, width).alpha(alpha))
            }
        }
        f.gs = saved;
    }
}
