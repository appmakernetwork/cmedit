//! Page graphics, image resampling and shadings from PdfRenderSpec.
use super::*;
use crate::formats::image::Image;
use crate::vector::{Blend, Gradient, GradientKind, Spread};

fn state(t: &mut Checks) {
    let s = render(doc(
        "",
        "q 10 10 50 50 re W n 1 0 0 rg 0 0 200 100 re f 0 0 1 rg 0 0 5 5 re f Q 0 1 0 rg 0 0 1 1 re f",
        vec![],
    ));
    t.ok(5360,matches!(contents(&s),[a,b]if solid(b).is_some()&&group(a).is_some_and(|g|
        matches!(g.clip.as_deref(),Some([_]))&&g.children.len()==2&&g.children.iter().all(|c|solid(c).is_some()))));
    let s = render(doc(
        "/ExtGState << /A << /ca 0.5 >> /M << /BM /Multiply >> >>",
        "/A gs 1 0 0 rg 0 0 10 10 re f /M gs 0 0 10 10 re f",
        vec![],
    ));
    // Rust carries opacity and a one-object blend directly on the leaf.
    t.ok(
        5361,
        contents(&s)
            .iter()
            .any(|n| solid(n) == Some(RED) && near(n.opacity, 0.5)),
    );
    t.ok(
        5362,
        contents(&s)
            .iter()
            .any(|n| n.blend == Blend::Multiply && matches!(n.op, Kind::Fill(..))),
    );
    t.ok(
        5363,
        s.nodes.len() == 2
            && group(&s.nodes[1]).is_some_and(|g| g.clip.is_some())
            && contents(&s).len() == 2,
    );
    let screen = render(doc(
        "/ExtGState << /M << /BM /Screen >> >>",
        "/M gs 1 0 0 rg 0 0 10 10 re f",
        vec![],
    ));
    // A clipped group isolates the page in the Rust compositor. Blending
    // against the white paper instead would turn the red square white.
    let output = crate::vector::render(&screen, 200, 100, Matrix::ID, WHITE, &|| false).unwrap();
    t.eq(5364, output.image.pixels[95 * 200 + 5], RED);
    let b = render(doc(
        "/ExtGState << /A << /ca 0.5 /CA 0.5 >> >>",
        "/A gs 10 10 50 50 re B",
        vec![],
    ));
    let ops = all(&b.nodes);
    t.eq(
        5365,
        (
            ops.iter()
                .filter(|(_, n)| matches!(n.op, Kind::Fill(..)))
                .count(),
            ops.iter()
                .filter(|(_, n)| matches!(n.op, Kind::Stroke(..)))
                .count(),
        ),
        (2, 1),
    );
    let m = render(doc(
        "/ExtGState << /S << /SMask << /S /Luminosity /G 10 0 R /BC [0.5] >> >> >>",
        "2 0 0 2 0 0 cm /S gs 1 0 0 rg 0 0 10 10 re f",
        vec![(
            10,
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 50 50] /Group << /S /Transparency /CS /DeviceGray >>",
                "1 g 0 0 20 20 re f",
            ),
        )],
    ));
    let masks = groups(&m)
        .into_iter()
        .filter_map(|(m, g)| {
            g.mask
                .as_ref()
                .map(|(nodes, luma)| (m, nodes.as_ref(), *luma))
        })
        .collect::<Vec<_>>();
    t.ok(5366,matches!(masks.as_slice(),[(base,[bg,sub],true)] if solid(bg)==Some([128,128,128,255])&&group(sub).is_some()&&near((*base*sub.m).0,2.)&&near((*base*sub.m).3,-2.)));
}
// A PDF stencil is an image clipping the current paint.
fn stencils(s: &Scene) -> Vec<(Matrix, &Image, Option<Pixel>)> {
    groups(s)
        .into_iter()
        .filter_map(|(m, g)| {
            let [clip] = g.clip.as_deref()? else {
                return None;
            };
            let Kind::Image(img, _) = &clip.op else {
                return None;
            };
            Some((m * clip.m, img.as_ref(), g.children.first().and_then(solid)))
        })
        .collect()
}
fn images(s: &Scene) -> Vec<&Image> {
    all(&s.nodes)
        .into_iter()
        .filter_map(|(_, n)| match &n.op {
            Kind::Image(img, _) => Some(img.as_ref()),
            _ => None,
        })
        .collect()
}
fn resampling(t: &mut Checks) {
    let s = render(doc(
        "/XObject << /M 10 0 R >>",
        "0 1 0 rg 10 0 0 10 0 0 cm /M Do",
        vec![(
            10,
            stream(
                "/Type /XObject /Subtype /Image /Width 8 /Height 1 /ImageMask true /BitsPerComponent 1",
                [15],
            ),
        )],
    ));
    let ms = stencils(&s);
    t.ok(
        5367,
        matches!(ms.as_slice(),[(_,i,Some(GREEN))] if i.width==8),
    );
    t.ok(5368,matches!(ms.as_slice(),[(m,_,_)] if close(origin(*m),0.,90.)&&close(m.map(Point::new(1.,1.)),10.,100.)));
    let pixels = (0..200u8)
        .flat_map(|y| (0..200u8).flat_map(move |x| [x, y, 128]))
        .collect::<Vec<_>>();
    let picture = |body: &str| {
        render(doc(
            "/XObject << /I 10 0 R /M 11 0 R >>",
            body,
            vec![
                (
                    10,
                    stream(
                        "/Type /XObject /Subtype /Image /Width 200 /Height 200 /ColorSpace /DeviceRGB /BitsPerComponent 8",
                        &pixels,
                    ),
                ),
                (
                    11,
                    stream(
                        "/Type /XObject /Subtype /Image /Width 160 /Height 160 /ImageMask true /BitsPerComponent 1",
                        [15; 3200],
                    ),
                ),
            ],
        ))
    };
    let sizes = |body| {
        images(&picture(body))
            .iter()
            .map(|i| (i.width, i.height))
            .collect::<Vec<_>>()
    };
    t.eq(5369, sizes("q 9 0 0 4.5 0 0 cm /I Do Q"), [(75, 38)]);
    t.eq(5370, sizes("q 200 0 0 100 0 0 cm /I Do Q"), [(200, 200)]);
    t.eq(
        5371,
        stencils(&picture("q 9 0 0 9 0 0 cm /M Do Q"))
            .iter()
            .map(|(_, i, _)| (i.width, i.height))
            .collect::<Vec<_>>(),
        [(75, 75)],
    );
    t.eq(
        5372,
        sizes("q 9 0 0 9 0 0 cm /I Do Q q 18 0 0 18 0 0 cm /I Do Q q 9 0 0 9 0 0 cm /I Do Q"),
        [(75, 75), (150, 150), (150, 150)],
    );
    let s = picture("q 0.96 0 0 0.96 0 0 cm /I Do Q");
    t.ok(5373,matches!(images(&s).as_slice(),[i]if i.width==8&&i.pixels[0][0].abs_diff(12)<=1&&i.pixels[0][2].abs_diff(128)<=1));
}
fn gradients(s: &Scene) -> Vec<&Gradient> {
    all(&s.nodes)
        .into_iter()
        .filter_map(|(_, n)| match &n.op {
            Kind::Fill(_, Brush::Gradient(g), _) => Some(g.as_ref()),
            _ => None,
        })
        .collect()
}
fn shading(t: &mut Checks) {
    let linear = |ext: &str| {
        render(doc(
            &format!(
                "/Shading << /S << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 100 0] {ext} /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >>"
            ),
            "/S sh",
            vec![],
        ))
    };
    for (id, ext, spread) in [
        (5374, "/Extend [true false]", Spread::PadStart),
        (5375, "/Extend [false true]", Spread::PadEnd),
        (5376, "", Spread::None),
    ] {
        t.eq(
            id,
            gradients(&linear(ext))
                .iter()
                .filter(|g| matches!(g.kind, GradientKind::Linear(..)))
                .map(|g| g.spread)
                .collect::<Vec<_>>(),
            [spread],
        );
    }
    t.eq(
        5377,
        gradients(&linear(""))
            .iter()
            .map(|g| g.stops.len())
            .collect::<Vec<_>>(),
        [2],
    );
    let r = render(doc(
        "/Shading << /S << /ShadingType 3 /ColorSpace /DeviceGray /Coords [50 50 0 50 50 40] /Extend [false true] /Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >> >> >>",
        "/S sh",
        vec![],
    ));
    t.ok(5378,matches!(gradients(&r).as_slice(),[g] if matches!(g.kind,GradientKind::Radial{inner:0.,radius:40.,..})&&g.spread==Spread::PadEnd));
    let mesh = [
        0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255,
    ];
    let s = render(doc(
        "/Shading << /S 10 0 R >>",
        "/S sh",
        vec![(
            10,
            stream(
                "/ShadingType 4 /ColorSpace /DeviceRGB /BitsPerCoordinate 8 /BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 255 0 255 0 1 0 1 0 1]",
                mesh,
            ),
        )],
    ));
    t.ok(5379,matches!(contents(&s),[n]if matches!(&n.op,Kind::Mesh(m)if m.len()==1&&m[0].colors[0]==RED)));
    let s = render(doc(
        "/Pattern << /P 10 0 R >>",
        "2 0 0 2 0 0 cm /Pattern cs /P scn 0 0 10 10 re f",
        vec![(
            10,
            stream(
                "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 5 5] /XStep 5 /YStep 5 /Resources << >>",
                "0 0 1 1 re f",
            ),
        )],
    ));
    let transforms = all(&s.nodes)
        .into_iter()
        .filter_map(|(_, n)| match n.op {
            Kind::Fill(_, Brush::Pattern { transform, .. }, _) => Some(transform),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.eq(5380, transforms, [Matrix::scale(0.5, 0.5)]);
}
pub(super) fn run(t: &mut Checks) {
    state(t);
    resampling(t);
    shading(t);
}
