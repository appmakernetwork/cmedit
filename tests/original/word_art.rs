//! Common inputs and scene checks for DocxChartSpec and DocxDrawSpec.
use crate::{
    formats::zip::Archive,
    vector::{Brush, GradientKind, Kind, Node, Path, Rect, Verb},
};
use std::{collections::HashMap, io::Cursor, sync::LazyLock};

fn inputs() -> &'static HashMap<String, String> {
    static FILES: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        let mut zip = Archive::open(Cursor::new(
            include_bytes!("../data/docx/objects.zip").as_slice(),
        ))
        .unwrap();
        let names = zip
            .entries
            .iter()
            .map(|e| e.name.clone())
            .collect::<Vec<_>>();
        assert_eq!(names.len(), 107);
        names
            .into_iter()
            .map(|key| {
                let data = zip.text(&key).unwrap();
                (key, data)
            })
            .collect()
    });
    &FILES
}
pub(super) fn input(name: &str) -> &'static str {
    &inputs()[name]
}
pub(super) fn xml(id: usize, i: usize) -> &'static str {
    input(&format!("{id}.{i}.xml"))
}
pub(super) fn inside(r: Rect, b: Rect) -> bool {
    r.x >= b.x - 0.5
        && r.y >= b.y - 0.5
        && r.right() <= b.right() + 0.5
        && r.bottom() <= b.bottom() + 0.5
}
pub(super) fn finite_path(path: &Path) -> bool {
    path.0.iter().all(|v| match v {
        Verb::Move(p) | Verb::Line(p) => p.valid(),
        Verb::Cubic(a, b, c) => a.valid() && b.valid() && c.valid(),
        Verb::Close => true,
    })
}
fn brush(b: &Brush) -> bool {
    match b {
        Brush::Gradient(g) => {
            g.transform.valid()
                && g.stops.iter().all(|(v, _)| v.is_finite())
                && match g.kind {
                    GradientKind::Linear(a, b) => a.valid() && b.valid(),
                    GradientKind::Radial {
                        center,
                        radius,
                        focal,
                        inner,
                    } => center.valid() && focal.valid() && radius.is_finite() && inner.is_finite(),
                }
        }
        Brush::Pattern {
            transform, items, ..
        } => transform.valid() && finite(items),
        Brush::Solid(_) => true,
        Brush::Sampled(_, m) => m.valid(),
    }
}
pub(super) fn finite(nodes: &[Node]) -> bool {
    nodes.iter().all(|n| {
        n.m.valid()
            && n.opacity.is_finite()
            && match &n.op {
                Kind::Fill(path, color, _) => finite_path(path) && brush(color),
                Kind::Stroke(path, color, pen) => {
                    finite_path(path)
                        && brush(color)
                        && pen.width.is_finite()
                        && pen.dash.iter().all(|v| v.is_finite())
                }
                Kind::Group(g) => {
                    finite(&g.children)
                        && g.clip.as_deref().is_none_or(finite)
                        && g.mask.as_ref().is_none_or(|(items, _)| finite(items))
                }
                Kind::Image(..) => true,
                // Neither chart nor drawing geometry uses PDF meshes or packed scans.
                Kind::Mesh(_) | Kind::RampMesh(..) | Kind::Scan(..) => false,
            }
    })
}

pub(super) fn drawing(raw: &str, w: f32, h: f32) -> (super::model::Object, Vec<String>) {
    use super::{
        draw,
        model::{Graphic, Model, Object},
        node,
        style::Theme,
    };
    let root = node::tree(raw).expect("original drawing XML");
    let mut o = Object {
        w,
        h,
        descent: 0.,
        float: None,
        rotate: 0.,
        graphic: Graphic::Placeholder,
        boxes: vec![],
    };
    let mut m = Model::default();
    draw::drawing(&root, &mut o, &Theme::default(), &mut |s| m.warn(s));
    (o, m.warnings)
}
pub(super) fn unknown_notes(name: &str) -> Vec<String> {
    let s = format!("<wps:wsp><wps:spPr><a:prstGeom prst='{name}'/></wps:spPr></wps:wsp>");
    drawing(&s, 100., 50.).1
}
