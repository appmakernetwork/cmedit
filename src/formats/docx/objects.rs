//! DrawingML objects remain in their own coordinate system until their
//! anchor is resolved by the paragraph layout.
use super::{
    model::*,
    node::{Element as E, Ns},
    package::Package,
    style::Sheet,
    *,
};
use crate::vector::{Node, Path, Rect};
fn emu(e: &E<'_>, key: &str) -> f32 {
    e.number(key).unwrap_or(0.) / 12700.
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
pub fn parse(
    e: &E<'_>,
    base: &str,
    pkg: &Package,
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
        labels: vec![],
        float: floating,
        rotate,
    };
    if e.ns == Ns::Math {
        let text = e.words();
        obj.w = font
            .shape(&text)
            .iter()
            .map(|g| g.advance)
            .sum::<f32>()
            .max(1.);
        obj.h = font.size() * 1.3;
        obj.descent = font.size() * 0.25;
        obj.labels.push(Label {
            text: text.into(),
            font: font.clone(),
            rect: Rect::new(0., 0., obj.w, obj.h),
            align: Align::Left,
        });
        obj.graphic = Graphic::Shape(vec![]);
        return obj;
    }
    if let Some(blip) = e
        .find("svgBlip")
        .or_else(|| e.find("blip"))
        .or_else(|| e.find("imagedata"))
    {
        let id = blip.attr("embed");
        let id = if id.is_empty() { blip.attr("id") } else { id };
        if let Some(path) = pkg.link(base, &id)
            && let Some(data) = pkg.bytes(path)
        {
            let crop = e.find("srcRect").map_or([0.; 4], |r| {
                ["l", "t", "r", "b"].map(|k| (r.number(k).unwrap_or(0.) / 100000.).clamp(-1., 1.))
            });
            let opacity = blip
                .find("alphaModFix")
                .and_then(|n| n.number("amt"))
                .map_or(1., |n| (n / 100000.).clamp(0., 1.));
            obj.graphic = Graphic::Image {
                data,
                crop,
                opacity,
                svg: path.to_ascii_lowercase().ends_with(".svg"),
            };
        }
    } else if let Some(shape) = e.find("spPr") {
        let r = Rect::new(0., 0., w, h);
        let fill = shape
            .find("srgbClr")
            .and_then(|f| style::rgb(&f.val()))
            .or_else(|| {
                shape
                    .find("schemeClr")
                    .and_then(|c| sheet.theme.get(&c.val()))
            })
            .unwrap_or([80, 120, 180, 255]);
        obj.graphic = Graphic::Shape(vec![Node::fill(Path::rect(r), fill)]);
        if let Some(text) = e.find("txbxContent") {
            obj.labels.push(Label {
                text: text.words().into(),
                font: font.clone(),
                rect: r.pad(-4.),
                align: Align::Center,
            })
        }
    }
    obj
}
