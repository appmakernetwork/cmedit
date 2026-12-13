use super::*;

#[derive(Clone, Copy)]
struct Vertex {
    point: Point,
    entry: Point,
    exit: Point,
    skip: bool,
}
fn vertices(path: &Path, skip: &[usize]) -> Vec<Vec<Vertex>> {
    let mut all = vec![];
    let mut contour = Vec::<Vertex>::new();
    for (index, verb) in path.0.iter().enumerate() {
        if let Verb::Move(p) = *verb {
            if !contour.is_empty() {
                all.push(std::mem::take(&mut contour))
            }
            contour.push(Vertex {
                point: p,
                entry: Point::default(),
                exit: Point::default(),
                skip: false,
            });
            continue;
        }
        let Some(start) = contour.first().map(|v| v.point) else {
            continue;
        };
        let prev = contour.last_mut().unwrap();
        let (point, exit, entry) = match *verb {
            Verb::Cubic(a, b, p) => {
                let dir = |v: Point, fallback: Point| if v.length() > 1e-7 { v } else { fallback };
                (
                    p,
                    dir(a - prev.point, dir(b - prev.point, p - prev.point)),
                    dir(p - b, dir(p - a, p - prev.point)),
                )
            }
            _ => {
                let p = if let Verb::Line(p) = *verb { p } else { start };
                (p, p - prev.point, p - prev.point)
            }
        };
        prev.exit = exit.unit();
        contour.push(Vertex {
            point,
            entry: entry.unit(),
            exit: Point::default(),
            skip: skip.binary_search(&index).is_ok(),
        })
    }
    if !contour.is_empty() {
        all.push(contour)
    }
    all
}
impl<'a> Builder<'a, '_, '_> {
    pub(super) fn markers(
        &mut self,
        id: usize,
        p: &Path,
        width: f32,
        st: &Style<'a>,
    ) -> Option<Node> {
        let ids = ["marker-start", "marker-mid", "marker-end"].map(|key| {
            let value = st.prop(key);
            self.reference(if value.is_empty() {
                st.prop("marker")
            } else {
                value
            })
        });
        let mut out = vec![];
        let skip = self.arc_points.get(&id).map_or(&[][..], Vec::as_slice);
        for points in vertices(p, skip) {
            for (i, v) in points.iter().enumerate() {
                if v.skip {
                    continue;
                }
                if self.work.steps == 0 || out.len() >= 32_768 {
                    self.work.warn("SVG marker limit");
                    return combine(out);
                }
                let role = if i == 0 {
                    0
                } else if i + 1 == points.len() {
                    2
                } else {
                    1
                };
                let Some(id) = ids[role] else { continue };
                if !self.enter(id) {
                    continue;
                }
                let item = self.marker(id, *v, role, width, st);
                self.active.pop();
                if let Some(item) = item {
                    out.push(item)
                }
            }
        }
        combine(out)
    }
    fn marker(
        &mut self,
        id: usize,
        v: Vertex,
        role: usize,
        width: f32,
        st: &Style<'a>,
    ) -> Option<Node> {
        let e = self.get(id);
        if e.tag != "marker" {
            return None;
        }
        let w = length(e.get("markerWidth"), st.size.x, st.em).unwrap_or(3.);
        let h = length(e.get("markerHeight"), st.size.y, st.em).unwrap_or(3.);
        let dest = Rect::new(0., 0., w, h);
        if !sized(dest) {
            return None;
        }
        let r = bounds(e.get("viewBox")).unwrap_or(dest);
        let to_rect = r.fit(dest, e.get("preserveAspectRatio"));
        let spec = e.get("orient");
        let angle = if spec == "auto" || spec == "auto-start-reverse" {
            let d = v.exit + v.entry;
            let angle = if d.length() < 1e-6 {
                v.entry.y.atan2(v.entry.x) + std::f32::consts::FRAC_PI_2
            } else {
                d.y.atan2(d.x)
            };
            if spec == "auto-start-reverse" && role == 0 {
                angle + std::f32::consts::PI
            } else {
                angle
            }
        } else {
            values::angle(spec).unwrap_or(0.)
        };
        let local = self.definition(id, st).scaled(r);
        let pivot = to_rect.map(Point::new(local.x(e.get("refX")), local.y(e.get("refY"))));
        let k = if e.get("markerUnits") == "userSpaceOnUse" {
            1.
        } else {
            width
        };
        let m = Matrix::translate(v.point.x, v.point.y)
            * Matrix::rotate(angle)
            * Matrix::scale(k, k)
            * Matrix::translate(-pivot.x, -pivot.y);
        let child = self.children(e, &local)?.at(to_rect);
        Some(
            if e.get("overflow") == "visible" {
                child
            } else {
                clip_rect(child, dest)
            }
            .at(m),
        )
    }
}
