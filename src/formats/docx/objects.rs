//! DrawingML objects remain in their own coordinate system until their
//! anchor is resolved by the paragraph layout.
use super::{
    model::*,
    node::{Element as E, Ns},
    package::Package,
    style::Sheet,
    *,
};

fn emu(e: &E<'_>, key: &str) -> f32 {
    e.number(key).unwrap_or(0.) / 12700.
}
pub(super) fn fraction(n: f32) -> f32 {
    (n / 100000.).clamp(-1., 1.)
}
fn position(n: Option<&E<'_>>) -> Anchor {
    let Some(e) = n else { return Anchor::default() };
    let anchor = e.attr("relativeFrom");
    Anchor {
        absolute: anchor == "page",
        paragraph: matches!(anchor.as_ref(), "paragraph" | "line" | "character"),
        offset: e
            .child("posOffset")
            .and_then(|c| c.text.trim().parse::<i64>().ok())
            .map_or(0., |x| (x as f32 / 12700.).clamp(-32000., 32000.)),
        align: e
            .child("align")
            .map_or(Align::Left, |n| match n.text.as_ref() {
                "bottom" => Align::Right,
                t => Align::parse(t),
            }),
    }
}
fn anchor(e: &E<'_>) -> Float {
    Float {
        horizontal: position(e.child("positionH")),
        vertical: position(e.child("positionV")),
        distance: ["distT", "distR", "distB", "distL"].map(|key| emu(e, key)),
        behind: matches!(e.attr("behindDoc").as_ref(), "true" | "1"),
        wrap: if e.child("wrapTopAndBottom").is_some() {
            Wrap::TopBottom
        } else if e
            .children
            .iter()
            .any(|n| matches!(n.name, "wrapSquare" | "wrapTight" | "wrapThrough"))
        {
            Wrap::Square
        } else {
            Wrap::None
        },
    }
}
/// Charts have already been laid out at the requested extent. A page
/// anchor or rotation is per placement and does not affect this content.
/// Weak entries cannot keep an otherwise discarded text box alive.
pub type Charts<'a> = HashMap<(&'a str, u32, u32), std::sync::Weak<chart::Chart>>;

pub fn parse<'a>(
    e: &E<'_>,
    base: &str,
    pkg: &'a Package,
    charts: &mut Charts<'a>,
    sheet: &mut Sheet<'_>,
    font: &Arc<Font>,
) -> Object {
    let floating = e.find("anchor").map(anchor);
    let (w, h) = e
        .find("extent")
        .or_else(|| e.find("ext"))
        .map_or((96., 64.), |s| {
            (emu(s, "cx").clamp(1., 3168.), emu(s, "cy").clamp(1., 3168.))
        });
    let rotate = e
        .find("xfrm")
        .and_then(|t| t.number("rot"))
        .map_or(0., |v| (v / 60000.).to_radians());
    let mut obj = Object {
        w,
        h,
        descent: 0.,
        graphic: Graphic::Placeholder,
        boxes: vec![],
        float: floating,
        rotate,
    };
    if e.ns == Ns::Math {
        math::equation(e, sheet, font, &mut obj);
        return obj;
    }
    if let Some(chart) = e.find("chart") {
        if let Some(path) = pkg.link(base, &chart.attr("id")) {
            let key = (path, w.to_bits(), h.to_bits());
            if let Some(c) = charts.get(&key).and_then(std::sync::Weak::upgrade) {
                obj.graphic = Graphic::Chart(c);
            } else if let Some(text) = pkg.xml(path).filter(|s| s.len() <= 4 * 1024 * 1024)
                && let Some(root) = node::tree(text)
            {
                chart::render(&mut obj, &root, sheet);
                if let Graphic::Chart(c) = &obj.graphic
                    && charts.len() < 128
                {
                    charts.insert(key, Arc::downgrade(c));
                }
            }
        }
        return obj;
    }
    // svgBlip is an optional replacement inside blip. Keep the original
    // raster when its relationship or the SVG part is missing. Crop and
    // alpha belong to the picture and still apply to the replacement.
    let blip = e.find("blip").or_else(|| e.find("imagedata"));
    let source = |n: &E<'_>| {
        let id = n.attr("embed");
        let id = if id.is_empty() { n.attr("id") } else { id };
        let path = pkg.link(base, &id)?;
        Some((path, pkg.bytes(path)?))
    };
    if let Some((path, data)) = e
        .find("svgBlip")
        .and_then(source)
        .or_else(|| blip.and_then(source))
    {
        let crop = e.find("srcRect").map_or([0.; 4], |r| {
            ["l", "t", "r", "b"].map(|k| fraction(r.number(k).unwrap_or(0.)))
        });
        let opacity = blip
            .and_then(|n| n.find("alphaModFix"))
            .and_then(|n| n.number("amt"))
            .map_or(1., |n| (n / 100000.).clamp(0., 1.));
        obj.graphic = Graphic::Image {
            data,
            crop,
            opacity,
            svg: path.to_ascii_lowercase().ends_with(".svg"),
        };
    }
    obj
}
