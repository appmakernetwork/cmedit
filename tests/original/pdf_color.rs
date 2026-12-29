//! PdfImageSpec's colour cases. Rust exposes RGBA8 at the colour-space
//! boundary, so quantise the original expected component values once.
use super::{Pdf, Space, Value};
use crate::{
    formats::pdf::{
        original_pdf::stream,
        original_pdf_images::initial,
        original_pdf_objects::{doc, value},
    },
    original::Checks,
    vector::Pixel,
};
fn rgb(v: [f32; 3]) -> Pixel {
    let [r, g, b] = v.map(|x| (x * 255.).round() as u8);
    [r, g, b, 255]
}
fn near(a: Pixel, b: Pixel) -> bool {
    a.into_iter().zip(b).all(|(u, v)| u.abs_diff(v) <= 2)
}
pub(crate) fn run(t: &mut Checks) {
    let objects = vec![
        (
            10,
            b"<< /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [1 0 0] /N 1 >>".to_vec(),
        ),
        (
            11,
            stream(
                "/FunctionType 4 /Domain [0 1 0 1] /Range [0 1]",
                "{ add 2 div }",
            ),
        ),
        (12, stream("/N 4", "profile")),
        (13, stream("/N 3 /Alternate /DeviceGray", "profile")),
        (14, stream("", [255, 0, 0, 0, 0, 255])),
    ];
    let f = Pdf::open(doc("", objects)).unwrap();
    let res = value(
        "<< /ColorSpace << /DefaultRGB [/CalRGB << /WhitePoint [0.9505 1 1.089] >>] /CS0 [/Indexed /DeviceRGB 1 <ff000000ff00>] /Loop /Loop >> >>",
    );
    let parse = |r: &Value, name: &str| {
        let mut budget = super::super::MAX_STREAM;
        Space::parse(&f, r, &value(name), &mut budget, 0)
    };
    let space = |s: &str| parse(&Value::Null, s).unwrap();
    let scoped = |s: &str| parse(&res, s);
    let white = [255; 4];
    let black = [0, 0, 0, 255];
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let ink = [
        [0.; 4],
        [0., 0., 0., 1.],
        [1., 0., 0., 0.],
        [1.; 4],
        [0.5, 0., 0., 0.],
        [2., -1., 0., 0.],
    ];
    let cyan = rgb([0., 0.6784, 0.9373]);
    t.eq(
        4469,
        ink.map(|c| Space::Cmyk.pixel(&c)),
        [
            white,
            rgb([0.1373, 0.1216, 0.1255]),
            cyan,
            black,
            rgb([0.5, 0.8392, 0.96865]),
            cyan,
        ],
    );
    let icc = space("[/ICCBased 12 0 R]");
    let mixed = [0.3, 0.2, 0.1, 0.4];
    t.eq(4470, icc.pixel(&mixed), Space::Cmyk.pixel(&mixed));
    t.eq(
        4471,
        [Space::Gray.pixel(&[2.]), Space::Rgb.pixel(&[0.1, -1.])],
        [white, rgb([0.1, 0., 0.])],
    );
    let lab = space("[/Lab << >>]");
    let whites = ["0.9505 1 1.089", "0.9642 1 0.8249"]
        .map(|wp| space(&format!("[/Lab << /WhitePoint [{wp}] >>]")).pixel(&[100., 0., 0.]));
    t.ok(
        4472,
        whites.iter().all(|&x| near(x, white)) && near(lab.pixel(&[0.; 3]), black),
    );
    let [r, g, b, _] = lab.pixel(&[54., 80., 67.]);
    t.ok(4473, r >= 230 && g <= 63 && b <= 63);
    let gray = space("[/CalGray << /WhitePoint [0.9505 1 1.089] >>]").pixel(&[0.5]);
    t.ok(4474, (gray[0] as f32 / 255. - 0.7354).abs() <= 0.01);
    let indexed = scoped("/CS0").unwrap();
    t.eq(4475, [1., 7.].map(|x| indexed.pixel(&[x])), [green; 2]);
    t.eq(
        4476,
        space("[/Indexed /DeviceRGB 1 14 0 R]").pixel(&[0.]),
        red,
    );
    t.eq(
        4477,
        space("[/Separation /Spot /DeviceRGB 10 0 R]").pixel(&[0.5]),
        rgb([1., 0.5, 0.5]),
    );
    t.eq(
        4478,
        space("[/Separation /All /DeviceRGB 10 0 R]").pixel(&[1.]),
        red,
    );
    t.eq(
        4479,
        space("[/DeviceN [/A /B] /DeviceGray 11 0 R]").pixel(&[0.2, 0.6]),
        rgb([0.4; 3]),
    );
    t.ok(
        4480,
        matches!(
            space("[/Separation /None /DeviceGray 10 0 R]"),
            Space::Invisible(1)
        ) && matches!(
            space("[/DeviceN [/None /None] /DeviceGray 11 0 R]"),
            Space::Invisible(2)
        ),
    );
    let k = [0., 0., 0., 1.];
    t.eq(
        4481,
        (icc.channels(), icc.pixel(&k)),
        (4, Space::Cmyk.pixel(&k)),
    );
    t.eq(4482, space("[/ICCBased 13 0 R]").channels(), 3);
    t.ok(
        4483,
        matches!(scoped("/DeviceRGB"), Some(Space::CalRgb(..))),
    );
    t.ok(4484, scoped("/Loop").is_none());
    t.ok(4485, scoped("/Nope").is_none());
    t.ok(
        4486,
        matches!(space("[/Pattern /DeviceRGB]"),Space::Pattern(p) if matches!(*p,Space::Rgb)),
    );
    let sep = "[/Separation /S /DeviceRGB 10 0 R]";
    t.eq(
        4487,
        ["/DeviceCMYK", "/DeviceRGB", sep].map(|s| initial(&f, value(s))),
        [
            Space::Cmyk.pixel(&k),
            Space::Rgb.pixel(&[0.; 3]),
            space(sep).pixel(&[1.]),
        ]
        .map(Some),
    );
    let ranges = |s: &Space, bits| {
        (0..s.channels())
            .map(|i| s.range(i, bits))
            .collect::<Vec<_>>()
    };
    let lab = space("[/Lab << /WhitePoint [1 1 1] /Range [-10 10 -20 20] >>]");
    t.eq(
        4488,
        [ranges(&Space::Rgb, 8), ranges(&indexed, 4), ranges(&lab, 8)],
        [
            vec![(0., 1.); 3],
            vec![(0., 15.)],
            vec![(0., 100.), (-10., 10.), (-20., 20.)],
        ],
    );
}
