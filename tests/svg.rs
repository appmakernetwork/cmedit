use cmedit::{
    formats::{image::Image, inflate::crc32, svg},
    vector::{self, Kind, Matrix, Pixel, Scene},
};
use std::sync::Arc;
const RED: Pixel = [255, 0, 0, 255];
const BLUE: Pixel = [0, 0, 255, 255];
const TEAL: Pixel = [0, 128, 128, 255];
const CLEAR: Pixel = [0; 4];
fn scene(body: &str) -> Scene {
    svg::parse(format!("<svg width='100' height='100'>{body}</svg>").as_bytes()).unwrap()
}
fn render(scene: &Scene) -> Image {
    let r = vector::render(scene, 100, 100, Matrix::ID, CLEAR, &|| false).unwrap();
    assert!(!r.exhausted);
    assert_eq!(r.skipped, 0);
    r.image
}
fn at(img: &Image, x: usize, y: usize) -> Pixel {
    img.pixels[y * img.width + x]
}

#[test]
fn root_sizing_and_namespaces() {
    assert!(svg::sniff("<?xml version='1.0'?><!--hi--><svg/>"));
    assert!(!svg::sniff("<html><svg/></html>"));
    assert!(svg::parse(b"<svg width='0'/>").is_err());
    assert!(svg::parse(b"<svg><g/></html>").is_err());
    let sc = svg::parse(b"<svg width='1in' viewBox='0 0 32 16'/>").unwrap();
    assert_eq!((sc.width, sc.height), (96., 48.));
    let sc=svg::parse(b"<svg width='100' height='50' viewBox='0 0 10 10'><rect width='50%' height='100%' fill='red'/></svg>").unwrap();
    let img = render(&sc);
    assert_eq!(at(&img, 24, 12), CLEAR);
    assert_eq!(at(&img, 25, 12), RED);
    assert_eq!(at(&img, 50, 12), CLEAR);
    let img = render(&scene(
        "<x:rect xmlns:x='urn:other' width='100' height='100'/><circle r='8' x:cx='50' cx='10' cy='20' fill='red'/>",
    ));
    assert_eq!(at(&img, 10, 20), RED);
    assert_eq!(at(&img, 50, 20), CLEAR)
}
#[test]
fn gzip_and_utf16() {
    let doc = b"<svg width='4' height='5'/>";
    let mut gz = vec![31, 139, 8, 8, 0, 0, 0, 0, 0, 3, b'x', 0, 1];
    let n = doc.len() as u16;
    gz.extend(n.to_le_bytes());
    gz.extend((!n).to_le_bytes());
    gz.extend(doc);
    gz.extend(crc32(doc).to_le_bytes());
    gz.extend((n as u32).to_le_bytes());
    assert_eq!(svg::decompress(&gz).unwrap(), doc);
    assert_eq!(svg::parse(&gz).unwrap().width, 4.);
    for i in 0..gz.len() {
        assert!(svg::decompress(&gz[..i]).is_err(), "{i}")
    }
    *gz.last_mut().unwrap() ^= 1;
    assert!(svg::decompress(&gz).is_err());
    let utf16: Vec<u8> = doc.iter().flat_map(|b| [*b, 0]).collect();
    assert_eq!(svg::parse(&utf16).unwrap().height, 5.);
    let utf16be: Vec<u8> = doc.iter().flat_map(|b| [0, *b]).collect();
    assert_eq!(svg::parse(&utf16be).unwrap().height, 5.);
}
#[test]
fn css_and_inheritance() {
    let img = render(&scene(
        r##"
      <style><![CDATA[/* a */ @import url(x); @media print {rect{fill:black}}
        rect{fill:blue} g > .c{fill:red} #i{fill:purple}
        .imp{fill:teal!important} [data-x="ok"]:first-child{fill:red}
        rect:hover{fill:black} ]]></style>
      <g><rect data-x="ok" width="10" height="10"/>
        <rect x="10" width="10" height="10" fill="red"/>
        <rect x="20" width="10" height="10" class="c"/>
        <rect x="30" width="10" height="10" class="imp" style="fill:red"/>
        <rect x="40" width="10" height="10" id="i" style="fill:blue"/>
      </g>
      <g color="red" fill="currentColor" visibility="hidden">
        <circle cx="10" cy="40" r="8"/>
        <circle cx="30" cy="40" r="8" color="blue" visibility="visible"/>
      </g>"##,
    ));
    for (x, w) in [RED, BLUE, RED, TEAL, BLUE].into_iter().enumerate() {
        assert_eq!(at(&img, x * 10 + 5, 5), w)
    }
    assert_eq!(at(&img, 10, 40), CLEAR);
    assert_eq!(at(&img, 30, 40), BLUE);
}
#[test]
fn gradients_patterns_and_fallback() {
    let img = render(&scene(
        r##"<defs>
        <linearGradient id="a"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient>
        <linearGradient id="b" href="#a" x2=".5" spreadMethod="reflect"/>
        <pattern id="p" width=".25" height=".25"><rect width="5" height="5" fill="teal"/></pattern></defs>
        <rect width="100" height="10" fill="url(#b)"/>
        <rect y="20" width="100" height="40" fill="url(#p)"/>
        <rect y="80" width="20" height="10" fill="url(#missing) red"/>"##,
    ));
    assert!(at(&img, 0, 5)[0] > 245);
    assert!(at(&img, 50, 5)[2] > 245);
    assert!(at(&img, 99, 5)[0] > 245);
    assert_eq!(at(&img, 27, 22), TEAL);
    assert_eq!(at(&img, 12, 22), CLEAR);
    assert_eq!(at(&img, 10, 85), RED);
}
#[test]
fn reuse_is_shared_and_bounded() {
    let sc = scene(
        "<defs><rect id='r' width='4' height='4'/></defs><use href='#r' fill='red'/><use x='10' href='#r' fill='red'/>",
    );
    let Kind::Group(g) = &sc.nodes[0].op else {
        panic!()
    };
    let Kind::Group(uses) = &g.children[0].op else {
        panic!()
    };
    let (Kind::Fill(a, ..), Kind::Fill(b, ..)) = (&uses.children[0].op, &uses.children[1].op)
    else {
        panic!()
    };
    assert!(Arc::ptr_eq(a, b));
    let img = render(&sc);
    assert_eq!(at(&img, 11, 1), RED);
    assert!(!scene("<g id='g'><use href='#g'/></g>").warnings.is_empty());
    assert!(!scene("<pattern id='p' width='1' height='1'><rect width='2' height='2' fill='url(#p)'/></pattern><rect width='10' height='10' fill='url(#p)'/>").warnings.is_empty());
    let mut xml = "<defs><rect id='s0' width='1' height='1'/>".to_owned();
    for j in 1..18 {
        xml += &format!(
            "<g id='s{j}'><use href='#s{n}'/><use href='#s{n}'/></g>",
            n = j - 1
        )
    }
    xml += "</defs><use href='#s17'/>";
    assert!(!scene(&xml).warnings.is_empty());
    assert!(svg::parse_with("<svg/>", &|_| None, &|| true).is_err());
}
#[test]
fn transforms_clip_luminance_and_group_opacity() {
    let img=render(&scene("<clipPath id='c' clipPathUnits='objectBoundingBox'><rect width='.5' height='1'/></clipPath>
        <mask id='m'><rect width='100%' height='100%' fill='#808080'/></mask>
        <g opacity='.5' transform='translate(20,10)' clip-path='url(#c)' mask='url(#m)'>
        <rect width='60' height='50' fill='red'/><rect width='40' height='40' fill='blue'/></g>"));
    assert_eq!(at(&img, 10, 10), CLEAR);
    let p = at(&img, 40, 30);
    assert_eq!(p[2], 255);
    assert!((63..=65).contains(&p[3]));
    assert_eq!(at(&img, 51, 30), CLEAR);
}
#[test]
fn filters_and_markers() {
    let img=render(&scene("<filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='100' height='100'>
       <feOffset in='SourceAlpha' dx='30' result='off'/><feFlood flood-color='blue'/>
       <feComposite in2='off' operator='in'/><feMerge><feMergeNode/><feMergeNode in='SourceGraphic'/></feMerge></filter>
       <rect width='10' height='10' fill='red' filter='url(#f)'/>
       <marker id='a' markerWidth='8' markerHeight='8' refX='4' refY='4' orient='auto'><circle fill='teal' r='4' cx='4' cy='4'/></marker>
       <path d='M10 50H30V70' marker='url(#a)' fill='none'/>"));
    assert_eq!(at(&img, 5, 5), RED);
    assert_eq!(at(&img, 35, 5), BLUE);
    for (x, y) in [(10, 50), (30, 50), (30, 70)] {
        assert_eq!(at(&img, x, y), TEAL)
    }
}
#[test]
fn text_paths_and_nested_images() {
    let img=render(&scene("<path id='p' d='M0 70H100' fill='none'/>
      <text fill='red' font-size='19'><textPath href='#p' startOffset='50%' text-anchor='middle'>Hi</textPath></text>
      <image width='30' height='30' href='data:image/svg+xml,%3Csvg%3E%3Crect%20width=%22100%22%20height=%22100%22%20fill=%22blue%22/%3E%3C/svg%3E'/>"));
    assert_eq!(at(&img, 10, 10), BLUE);
    assert!(
        img.pixels
            .chunks(100)
            .skip(50)
            .take(20)
            .flat_map(|row| &row[36..64])
            .filter(|p| p[0] > 160)
            .count()
            > 25
    );
}
#[test]
fn deeply_nested_elements_and_invalid_paints() {
    let sc = scene(&format!(
        "{}<rect width='2' height='2'/>{}",
        "<g>".repeat(90),
        "</g>".repeat(90)
    ));
    assert!(!sc.warnings.is_empty());
    let img = render(&scene(
        "<g fill='red'><ellipse cx='8' cy='8' rx='5' ry='auto' fill='bogus'/></g>",
    ));
    assert_eq!(at(&img, 8, 8), RED);
}
#[test]
fn svg_filter_colour_space_can_be_overridden() {
    for (name, n) in [("linearRGB", 188), ("sRGB", 128)] {
        let img = render(&scene(&format!(
            "<filter id='f' color-interpolation-filters='{name}'><feFlood flood-color='blue'/><feComposite in2='SourceGraphic' operator='arithmetic' k2='.5' k3='.5'/></filter><rect width='50' height='50' fill='yellow' filter='url(#f)'/>"
        )));
        assert_eq!(at(&img, 20, 20), [n, n, n, 255]);
    }
}
#[test]
fn path_arc_sweep_and_literal_style_definitions() {
    let sc = svg::parse(
        br#"<!DOCTYPE svg [<!ENTITY ink "fill:red;stroke:blue">]>
      <svg><path style="&ink;" d="M50 10 A40 40 0 0 1 90 50 L50 50Z"/></svg>"#,
    )
    .unwrap();
    let img = render(&sc);
    assert_eq!(at(&img, 55, 40), RED);
    assert_eq!(at(&img, 40, 40), CLEAR);
    assert_eq!(at(&img, 89, 11), CLEAR);
}

// Inspect text geometry independently of the colour threshold on a whole page.
fn text_fills(scene: &Scene) -> Vec<(Matrix, &vector::Path)> {
    fn visit<'a>(
        nodes: &'a [vector::Node],
        base: Matrix,
        out: &mut Vec<(Matrix, &'a vector::Path)>,
    ) {
        for item in nodes {
            let m = base * item.m;
            match &item.op {
                Kind::Group(group) => visit(&group.children, m, out),
                Kind::Fill(path, _, _) => out.push((m, path)),
                _ => (),
            }
        }
    }
    let mut out = vec![];
    visit(&scene.nodes, Matrix::ID, &mut out);
    out
}

fn mono_advance(c: char) -> f32 {
    let face = vector::font::bundled("monospace");
    face.advance(face.glyph(c).unwrap()) * 10.
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.002, "{a} != {b}");
}

#[test]
fn svg_path_text_stops_at_the_first_subpath_and_the_pen_leaves_at_its_end() {
    let step = mono_advance('A');
    let s=scene(&format!("<defs><path id='v' transform='translate(4 5)' d='M40 10v{} M60 50h30'/></defs>
        <text x='90' y='80' font-family='monospace' font-size='10'><textPath href='#v' x='70' y='25'>AAA</textPath>B</text>",step*2.));
    let glyphs = text_fills(&s);
    assert_eq!(glyphs.len(), 3);
    for (k, (m, _)) in glyphs.iter().take(2).enumerate() {
        near(m.0, 0.);
        near(m.1, 10.);
        near(m.4, 44.);
        near(m.5, 15. + step * k as f32);
    }
    let (after, _) = glyphs[2];
    near(after.0, 10.);
    near(after.4, 44.);
    near(after.5, 15. + step * 2.);
}

#[test]
fn svg_path_offsets_and_anchors_use_the_glyph_advance_before_spacing() {
    let step = mono_advance('A');
    let s=scene(&format!("<defs><path id='p' d='M0 50H100'/><path id='short' d='M0 75H{}'/></defs>
        <text font-family='monospace' font-size='10' text-anchor='middle'><textPath href='#p' startOffset='50%'>AA</textPath></text>
        <text font-family='monospace' font-size='10' letter-spacing='40'><textPath href='#short'>AA</textPath></text>",step));
    let glyphs = text_fills(&s);
    assert_eq!(glyphs.len(), 3);
    near(glyphs[0].0.4, 50. - step);
    near(glyphs[1].0.4, 50.);
    near(glyphs[2].0.5, 75.);
    let closed = scene(
        "<defs><path id='p' d='M20 20h50v20z'/></defs>
        <text font-size='10'><textPath href='#p' startOffset='80%'>A</textPath></text>",
    );
    assert!(text_fills(&closed)[0].0.0 < 0.);
}

#[test]
fn svg_text_keeps_baselines_and_anchors_across_nested_spans() {
    let s = scene(
        "<text x='10' y='40' font-family='monospace' font-size='10'>A<tspan baseline-shift='super'>B<tspan baseline-shift='sub'>C</tspan><tspan baseline-shift='baseline'>D</tspan></tspan><tspan baseline-shift='30%'>E</tspan><tspan alignment-baseline='middle'>F</tspan>G</text>",
    );
    let glyphs = text_fills(&s);
    assert_eq!(glyphs.len(), 7);
    for ((m, _), y) in glyphs.iter().zip([40., 36., 38., 40., 37., 42.5, 40.]) {
        near(m.5, y);
    }
    let step = mono_advance('A');
    let more = scene(
        "<text x='50' y='10' text-anchor='middle' font-family='monospace' font-size='10'>AA<tspan y='25' dx='3'>AA</tspan></text>",
    );
    let glyphs = text_fills(&more);
    near(glyphs[0].0.4, 50. - step);
    near(glyphs[2].0.4, 50. + step + 3.);
}

#[test]
fn svg_underlines_and_gradient_fills_span_spaces_and_letters() {
    let s = scene(
        "<text x='10' y='20' font-family='monospace' font-size='10' text-decoration='underline'>A A</text>",
    );
    let fills = text_fills(&s);
    assert_eq!(fills.len(), 3);
    let (m, line) = fills[2];
    let r = line.bounds().unwrap().map(m);
    let (center, thickness) = vector::font::bundled("monospace").metrics.underline;
    near(r.x, 10.);
    near(r.y + r.h / 2., 20. - center * 10.);
    near(r.y, 21.2);
    near(r.w, 2. * mono_advance('A') + mono_advance(' '));
    near(r.h, thickness * 10.);
    let gradient=scene("<linearGradient id='p'><stop stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient>
        <text fill='url(#p)' font-size='32' x='0' y='50'>AA</text>");
    assert_eq!(text_fills(&gradient).len(), 1);
    let img = render(&gradient);
    let mut left = 0;
    let mut right = 0;
    for (i, &[r, _, b, a]) in img.pixels.iter().enumerate() {
        if a > 128 && r > b && i % 100 < 14 {
            left += 1;
        }
        if a > 128 && b > r && i % 100 > 30 {
            right += 1;
        }
    }
    assert!(left > 10 && right > 10);
}

#[test]
fn svg_missing_glyphs_use_the_next_family() {
    let narrow = Arc::new(
        vector::font::Face::parse(include_bytes!("data/font/simple.ttf").as_slice().into(), 0)
            .unwrap(),
    );
    let wide = vector::font::bundled("monospace");
    let src = "<svg width='100' height='100'><text font-family='Test, Next' font-size='10' y='15'>AZA</text></svg>";
    let s = svg::parse_with_fonts(
        src,
        &|_| None,
        &|family, _, _| {
            if family.starts_with("Test") {
                Some(narrow.clone())
            } else if family == "Next" {
                Some(wide.clone())
            } else {
                None
            }
        },
        &|| false,
    )
    .unwrap();
    let fills = text_fills(&s);
    assert_eq!(fills.len(), 3);
    near(
        fills[1].0.4,
        10. * narrow.advance(narrow.glyph('A').unwrap()),
    );
    near(fills[2].0.4 - fills[1].0.4, mono_advance('Z'));
}
