use super::values::alpha;
use super::*;
use crate::formats::image;

fn rule(value: &str) -> Rule {
    if value == "evenodd" {
        Rule::EvenOdd
    } else {
        Rule::Nonzero
    }
}
impl Style<'_> {
    fn pen(&self, e: &Element) -> Pen {
        let stroke = self.prop("stroke-width");
        let mut dash: Vec<_> = self
            .prop("stroke-dasharray")
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|s| !s.is_empty())
            .take(1024)
            .map(|v| length(v, self.diag(), self.em).unwrap_or(-1.))
            .collect();
        if dash.iter().any(|v| *v < 0.) || !dash.iter().any(|v| *v > 0.) {
            dash.clear()
        }
        Pen {
            width: length(stroke, self.diag(), self.em).unwrap_or(1.),
            cap: match self.prop("stroke-linecap") {
                "square" => Cap::Square,
                "round" => Cap::Round,
                _ => Cap::Butt,
            },
            join: match self.prop("stroke-linejoin") {
                "round" => Join::Round,
                "bevel" => Join::Bevel,
                _ => Join::Miter,
            },
            miter: path::number(&mut self.prop("stroke-miterlimit"))
                .unwrap_or(4.)
                .max(1.),
            dash: dash.into(),
            offset: self.d(self.prop("stroke-dashoffset")),
            fixed: e.get("vector-effect") == "non-scaling-stroke",
            adjust: false,
        }
    }
}
fn data_uri(data: &str) -> Option<Vec<u8>> {
    let (meta, body) = data.strip_prefix("data:")?.split_once(',')?;
    if meta.ends_with(";base64") {
        return crate::encoding::decode64(
            &body
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .collect::<String>(),
        );
    }
    let mut bytes = body.bytes();
    let mut out = vec![];
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            ((bytes.next()? as char).to_digit(16)? * 16 + (bytes.next()? as char).to_digit(16)?)
                as u8
        } else {
            b
        })
    }
    Some(out)
}

impl<'a> Builder<'a, '_, '_> {
    pub(super) fn paint_shape(
        &mut self,
        id: usize,
        st: &Style<'a>,
        path: Arc<Path>,
        box_: Rect,
    ) -> Option<Node> {
        let e = self.get(id);
        if path.0.is_empty() {
            return None;
        }
        if st.clip {
            return Some(Node::new(Kind::Fill(
                path,
                WHITE.into(),
                rule(st.prop("clip-rule")),
            )));
        }
        let fill = match st.prop("fill") {
            "" => "black",
            v => v,
        };
        let fill = if e.tag == "line" {
            None
        } else {
            self.brush(st, fill, box_).map(|b| {
                let a = opacity(st.prop("fill-opacity"));
                let layered = a < 1. && matches!(b, Brush::Pattern { .. });
                let n = Node::new(Kind::Fill(path.clone(), b, rule(st.prop("fill-rule"))));
                if layered {
                    Node::group(vec![n]).alpha(a)
                } else {
                    n.alpha(a)
                }
            })
        };
        let stroke = st.prop("stroke");
        let has_markers = ["marker", "marker-start", "marker-mid", "marker-end"]
            .iter()
            .any(|k| st.prop(k).starts_with("url("));
        if matches!(stroke, "" | "none") && !has_markers {
            return fill;
        }
        let pen = Arc::new(st.pen(e));
        let stroke = if pen.width > 0. {
            self.brush(st, stroke, box_).map(|b| {
                Node::new(Kind::Stroke(path.clone(), b, pen.clone()))
                    .alpha(opacity(st.prop("stroke-opacity")))
            })
        } else {
            None
        };
        let markers = if has_markers {
            self.markers(id, &path, pen.width, st)
        } else {
            None
        };
        let mut parts = [fill, stroke, markers];
        let mut out = vec![];
        for k in st
            .prop("paint-order")
            .split_ascii_whitespace()
            .chain(["fill", "stroke", "markers"])
        {
            let i = match k {
                "fill" => 0,
                "stroke" => 1,
                "markers" => 2,
                _ => continue,
            };
            if let Some(n) = parts[i].take() {
                out.push(n)
            }
        }
        combine(out)
    }
    fn brush(&mut self, st: &Style<'a>, value: &str, bbox: Rect) -> Option<Brush> {
        if let Some((id, fallback)) = url(value) {
            if let Some(i) = self.tree.by_id(id)
                && self.enter(i)
            {
                let brush = self.server(i, st, bbox);
                self.active.pop();
                if brush.is_some() {
                    return brush;
                }
            }
            return color(fallback, st.current).map(Into::into);
        }
        color(value, st.current).map(Into::into)
    }
    fn server(&mut self, id: usize, st: &Style<'a>, bbox: Rect) -> Option<Brush> {
        let e = self.get(id);
        let pattern = match e.tag {
            "pattern" => true,
            "linearGradient" | "radialGradient" => false,
            _ => return None,
        };
        let mut chain = vec![id];
        while chain.len() < 24 {
            let Some(next) = self.tree.by_id(self.get(*chain.last()?).href()) else {
                break;
            };
            if chain.contains(&next) {
                break;
            }
            chain.push(next);
        }
        let attr = |k: &str| {
            chain
                .iter()
                .find_map(|&i| self.tree.get(i).attr(k))
                .unwrap_or("")
        };
        let units = attr(if pattern {
            "patternUnits"
        } else {
            "gradientUnits"
        });
        let local = units != "userSpaceOnUse";
        if local && !sized(bbox) {
            return None;
        }
        let box_m = if local { bbox.matrix() } else { Matrix::ID };
        let transform = box_m
            * path::transform(attr(if pattern {
                "patternTransform"
            } else {
                "gradientTransform"
            }))
            .unwrap_or_default();
        let (w, h) = if local {
            (1., 1.)
        } else {
            (st.size.x, st.size.y)
        };
        let diag = w.hypot(h) * std::f32::consts::FRAC_1_SQRT_2;
        let dim =
            |key: &str, base: f32, default: f32| length(attr(key), base, st.em).unwrap_or(default);
        let first = chain
            .iter()
            .find(|&&i| !self.get(i).children.is_empty())
            .copied()?;
        if pattern {
            let r = Rect::new(
                dim("x", w, 0.),
                dim("y", h, 0.),
                dim("width", w, 0.),
                dim("height", h, 0.),
            );
            if !sized(r) {
                return None;
            }
            let mut style = self.definition(first, st);
            let content = if let Some(v) = bounds(attr("viewBox")) {
                style = style.scaled(v);
                v.fit(r, attr("preserveAspectRatio"))
            } else {
                let local_contents = attr("patternContentUnits") == "objectBoundingBox";
                if local_contents {
                    style = style.scaled(Rect::new(0., 0., 1., 1.))
                }
                let c = if local_contents {
                    bbox.matrix()
                } else {
                    Matrix::ID
                };
                // Tile content starts at the tile's own origin.
                Matrix::translate(r.x, r.y)
                    * Matrix::scale(
                        if local { 1. / bbox.w } else { 1. },
                        if local { 1. / bbox.h } else { 1. },
                    )
                    * Matrix::scale(c.0, c.3)
            };
            let child = self.children(self.get(first), &style)?.at(content);
            return Some(Brush::Pattern {
                transform,
                tile: r,
                items: Arc::new([child]),
            });
        }
        let mut stops = vec![];
        let mut previous = 0f32;
        let style = self.definition(first, st);
        for &j in &self.get(first).children {
            if !self.work.charge(1) || stops.len() >= 8192 {
                break;
            }
            let stop = self.get(j);
            if stop.tag != "stop" {
                continue;
            }
            let current = color(stop.get("color"), style.current).unwrap_or(style.current);
            let c = color(stop.get("stop-color"), current).unwrap_or(BLACK);
            previous = previous.max(values::fraction(stop.get("offset")).unwrap_or(0.));
            stops.push((previous, alpha(c, opacity(stop.get("stop-opacity")))))
        }
        if stops.len() <= 1 {
            return stops.first().map(|v| Brush::Solid(v.1));
        }
        let kind = if e.tag == "linearGradient" {
            GradientKind::Linear(
                Point::new(dim("x1", w, 0.), dim("y1", h, 0.)),
                Point::new(dim("x2", w, w), dim("y2", h, 0.)),
            )
        } else {
            let center = Point::new(dim("cx", w, w / 2.), dim("cy", h, h / 2.));
            let radius = dim("r", diag, diag / 2.).max(0.);
            if radius <= 0. {
                return stops.last().map(|v| Brush::Solid(v.1));
            }
            let inner = dim("fr", diag, 0.).clamp(0., radius);
            let f = Point::new(dim("fx", w, center.x), dim("fy", h, center.y));
            let d = f - center;
            let focal = center + d.unit() * d.length().min((radius - inner) * 0.99999);
            GradientKind::Radial {
                center,
                radius,
                focal,
                inner,
            }
        };
        let spread = match attr("spreadMethod") {
            "repeat" => Spread::Repeat,
            "reflect" => Spread::Reflect,
            _ => Spread::Pad,
        };
        Some(Brush::Gradient(Arc::new(Gradient {
            kind,
            transform,
            stops: stops.into(),
            spread,
        })))
    }
    pub(super) fn decorate(
        &mut self,
        child: Node,
        e: &Element,
        st: &Style<'a>,
        geometry: Option<Rect>,
    ) -> Option<Node> {
        let blend = blend(e.get("mix-blend-mode"));
        let filter = e.get("filter");
        let clip = self.reference(e.get("clip-path"));
        let mask = self.reference(e.get("mask"));
        let filtered = !st.clip && !matches!(filter, "" | "none");
        let opacity = if st.clip { 1. } else { st.alpha };
        if clip.is_none() && mask.is_none() && !filtered && blend == Blend::Normal {
            return Some(child.alpha(opacity));
        }
        let bbox = geometry.or_else(|| child.bounds()).unwrap_or_default();
        let filters = if filtered {
            self.filter_chain(filter, st, bbox)?
        } else {
            vec![]
        };
        if filters.is_empty() && clip.is_none() && mask.is_none() && blend == Blend::Normal {
            return Some(child.alpha(opacity));
        }
        let mut group = Group {
            filters: filters.into(),
            children: Arc::new([child]),
            ..Default::default()
        };
        if let Some(id) = clip {
            if self.get(id).children.is_empty() {
                group.clip = Some(Arc::new([]));
            } else {
                let item = self.constraint(id, st, bbox, true)?;
                let nested = self
                    .get(id)
                    .children
                    .iter()
                    .any(|&i| self.reference(self.get(i).get("clip-path")).is_some());
                if nested && mask.is_none() {
                    group.mask = Some((Arc::new([item]), false));
                } else {
                    group.clip = Some(Arc::new([item]));
                }
            }
        }
        if let Some(id) = mask {
            let item = self.constraint(id, st, bbox, false)?;
            group.mask = Some((Arc::new([item]), self.get(id).get("mask-type") != "alpha"))
        }
        let mut node = Node::new(Kind::Group(group)).alpha(opacity);
        node.blend = blend;
        Some(node)
    }
    fn constraint(&mut self, id: usize, st: &Style<'a>, bbox: Rect, clip: bool) -> Option<Node> {
        let e = self.get(id);
        if !self.enter(id) {
            return None;
        }
        let mut inner = self.definition(id, st);
        inner.clip = clip;
        let local = e.get(if clip {
            "clipPathUnits"
        } else {
            "maskContentUnits"
        }) == "objectBoundingBox";
        let space = if local {
            inner = inner.scaled(Rect::new(0., 0., 1., 1.));
            bbox.matrix()
        } else {
            Matrix::ID
        };
        let content = self
            .children(e, &inner)
            .and_then(|n| self.decorate(n, e, &inner, None));
        self.active.pop();
        let node = content?.at(space * path::transform(e.get("transform")).unwrap_or_default());
        if clip {
            return Some(node);
        }
        let region = super::filters::region(e, st, bbox, e.get("maskUnits") != "userSpaceOnUse");
        Some(clip_rect(node, region))
    }

    fn asset(&mut self, id: usize) -> Option<(Node, Rect)> {
        if let Some(asset) = self.images.get(&id) {
            return Some(asset.clone());
        }
        let href = self.get(id).href().trim();
        if href.len() > self.work.bytes || self.work.pixels == 0 {
            return None;
        }
        let data = if href.starts_with("data:") {
            data_uri(href)?
        } else {
            (self.work.resources)(href)?
        };
        self.work.bytes = self.work.bytes.checked_sub(data.len())?;
        let (node, r) = if image::recognized(&data) {
            let img = image::read(&data).ok()?;
            self.work.pixels = self.work.pixels.checked_sub(img.width * img.height)?;
            let r = Rect::new(0., 0., img.width as f32, img.height as f32);
            let smooth = !matches!(
                self.get(id).get("image-rendering"),
                "pixelated" | "optimizeSpeed" | "crisp-edges"
            );
            (
                Node::new(Kind::Image(Arc::new(img), smooth)).at(r.matrix()),
                r,
            )
        } else {
            let scene = compile(
                &decode_checked(&data, self.work.stop).ok()?,
                self.work,
                self.level + 1,
            )
            .ok()?;
            let r = scene.view_box();
            (Node::group(scene.nodes), r)
        };
        self.images.insert(id, (node.clone(), r));
        Some((node, r))
    }
    pub(super) fn image(&mut self, id: usize, st: &Style<'a>) -> Option<Node> {
        let e = self.get(id);
        let Some((src, r)) = self.asset(id) else {
            self.work.warn("Unavailable external or embedded SVG image");
            return None;
        };
        let (w, h) = (
            length(e.get("width"), st.size.x, st.em),
            length(e.get("height"), st.size.y, st.em),
        );
        let p = st.pos(e);
        let dest = Rect::new(
            p.x,
            p.y,
            w.unwrap_or_else(|| h.unwrap_or(r.h) * r.w / r.h),
            h.unwrap_or_else(|| w.unwrap_or(r.w) * r.h / r.w),
        );
        if !sized(dest) {
            return None;
        }
        let aspect = e.get("preserveAspectRatio");
        let n = src.at(r.fit(dest, aspect));
        Some(if aspect.contains("slice") {
            clip_rect(n, dest)
        } else {
            n
        })
    }
}
