//! PdfImageSpec, inline content tokens and the image engine.
use super::{Engine, Frame, Lexer, State, Value, inline};
use crate::{
    formats::pdf::{Pdf, original_pdf_objects::doc},
    original::Checks,
    vector::Rect,
};

pub(crate) fn run(t: &mut Checks) {
    let mut left = 10000;
    let (dict, _) = inline(&mut Lexer::new(b"/BPC 4 /W 2 /H 1 ID 0 EI"), &mut left).unwrap();
    t.eq(4421, dict.get("BitsPerComponent").int(), Some(4));
    let tricky = b" EI \0\0";
    let data=b"q BI /W 2 /H 1 /CS /RGB /BPC 8 ID  EI \0\0\nEI Q BI /W 2 /H 1 /CS /G /BPC 8 /F /AHx ID 00ff> EI 1 0 0 RG";
    let mut lexer = Lexer::new(data);
    let (mut operands, mut images) = (vec![], vec![]);
    while let Some(token) = lexer.next() {
        if token == b"BI" {
            let Some((_, raw)) = inline(&mut lexer, &mut left) else {
                break;
            };
            images.push(raw);
        } else if token.first().is_some_and(u8::is_ascii_alphabetic) {
            operands.push(token);
        }
    }
    t.eq(4440, images, [&tricky[..], b"00ff>"]);
    t.eq(4441, operands, [&b"q"[..], b"Q", b"RG"]);
    let file = Pdf::open(doc("", vec![])).unwrap();
    let mut cx = Engine::new(&file, &|_, _, _| None, &|| false);
    cx.extracting = true;
    let mut frame = Frame::new(Value::Null, State::default(), Rect::new(0., 0., 200., 100.));
    let budget = cx.pixels;
    cx.interpret(&mut frame, data, &mut vec![]);
    t.ok(
        4442,
        frame.nodes.is_empty() && cx.pixels == budget && cx.images.is_empty(),
    );
    samples(t);
    masks(t);
    image_errors(t);
    inline_images(t);
    fuzz_images(t);
}

pub(in crate::formats::pdf) fn initial(file: &Pdf, space: Value) -> Option<crate::vector::Pixel> {
    let mut cx = Engine::new(file, &|_, _, _| None, &|| false);
    let mut frame = Frame::new(Value::Null, State::default(), Rect::new(0., 0., 200., 100.));
    cx.paint(&mut frame, b"cs", &[space]);
    match frame.gs.fill.brush {
        crate::vector::Brush::Solid(rgb) => Some(rgb),
        _ => None,
    }
}

// PDF image budgets count pixels. The source is one-bit mono, so the
// same 50-byte allowance fits 400 pixels, or five complete 72-pixel rows.
pub(in crate::formats::pdf) fn limited_fax(bytes: usize) -> Result<usize, &'static str> {
    use crate::formats::pdf::original_pdf_objects::{G4, value};
    let f = Pdf::open(doc("", vec![]))?;
    let mut cx = Engine::new(&f, &|_, _, _| None, &|| false);
    cx.pixels = bytes * 8;
    let dict = value(
        "<< /Width 72 /Height 20 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 72 >> >>",
    );
    cx.raw_image(&Value::Null, &dict, G4, false)
        .map(|im| im.height)
}

use crate::{
    formats::{
        image::Image,
        pdf::{
            color::Space,
            original_pdf::stream,
            original_pdf_objects::{G4, fax_pattern, mutations, stored},
        },
    },
    vector::{Kind, Matrix, Pixel},
};
type Bitmap = Result<Image, &'static str>;
const HEADER: &str = "/Type /XObject /Subtype /Image ";
const DCT: &str = "/Width 16 /Height 16 /ColorSpace /DeviceCMYK /BitsPerComponent 8 /Filter /DCTDecode /Decode [1 0 1 0 1 0 1 0]";
const JPEG: &[u8] = include_bytes!("../data/pdf_image/cmyk.jpg");
const FAX: &str = "/Width 72 /Height 20 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 72 >>";
fn fixture(dict: &str, raw: &[u8], extra: Vec<(usize, Vec<u8>)>) -> Bitmap {
    let mut objects = vec![(10, stream(dict, raw))];
    objects.extend(extra);
    let f = Pdf::open(doc("", objects))?;
    let mut cx = Engine::new(&f, &|_, _, _| None, &|| false);
    let frame = Frame::new(Value::Null, State::default(), Rect::new(0., 0., 200., 100.));
    cx.with_mask(&frame, f.lookup(10), f.raw(10).ok_or("Missing fixture")?)
        .map(|p| p.0)
}
fn image(dict: &str, raw: &[u8]) -> Bitmap {
    fixture(&format!("{HEADER}{dict}"), raw, vec![])
}
fn pixels(dict: &str, raw: &[u8]) -> Result<Vec<Pixel>, &'static str> {
    image(dict, raw).map(|img| img.pixels)
}
fn near(a: Pixel, b: Pixel, tol: u8) -> bool {
    a.into_iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}
fn samples(t: &mut Checks) {
    let quads = [
        [200., 30., 0., 0.],
        [0., 180., 60., 20.],
        [10., 10., 200., 0.],
        [0., 0., 0., 220.],
    ];
    t.ok(
        4518,
        image(DCT, JPEG).is_ok_and(|im| {
            [(3, 3), (12, 3), (3, 12), (12, 12)]
                .into_iter()
                .zip(quads)
                .all(|((x, y), c)| {
                    near(
                        im.pixels[y * im.width + x],
                        Space::Cmyk.pixel(&c.map(|x| x / 255.)),
                        4,
                    )
                })
        }),
    );
    let gray = |w, h, bpc, raw: &[u8]| {
        image(
            &format!("/Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent {bpc}"),
            raw,
        )
        .map(|i| i.pixels.iter().map(|p| p[0]).collect::<Vec<_>>())
    };
    // Packed MSB first, restarting on a byte boundary on the second row.
    t.eq(
        4519,
        gray(5, 2, 2, &[0x1b, 0, 0xf1, 0x80]),
        Ok(vec![0, 85, 170, 255, 0, 255, 255, 0, 85, 170]),
    );
    t.eq(
        4520,
        (gray(9, 1, 1, &[0xb0, 0x80]), gray(3, 1, 4, &[0x0f, 0x50])),
        (
            Ok(vec![255, 0, 255, 255, 0, 0, 0, 0, 255]),
            Ok(vec![0, 255, 85]),
        ),
    );
    t.eq(
        4521,
        gray(3, 1, 16, &[0, 0, 255, 255, 128, 0]),
        Ok(vec![0, 255, 128]),
    );
    t.eq(
        4522,
        [
            pixels(
                "/Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 4",
                &[0xf0, 0x50],
            ),
            pixels(
                "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Decode [1 0]",
                &[0],
            ),
        ],
        [Ok(vec![[255, 0, 85, 255]]), Ok(vec![[255; 4]])],
    );
    let mut inks = vec![];
    for c in [0, 37, 128, 255] {
        for m in [0, 200] {
            for y in [0, 90, 255] {
                for k in [0, 64, 255] {
                    inks.push([c, m, y, k]);
                }
            }
        }
    }
    let header = format!(
        "/Width {} /Height 1 /ColorSpace /DeviceCMYK /BitsPerComponent 8",
        inks.len()
    );
    t.ok(
        4523,
        pixels(&header, inks.as_flattened()).is_ok_and(|px| {
            px.len() == inks.len()
                && px
                    .iter()
                    .zip(inks)
                    .all(|(p, i)| near(*p, Space::Cmyk.pixel(&i.map(|x| x as f32 / 255.)), 1))
        }),
    );
    t.eq(4524,pixels("/Width 2 /Height 1 /ColorSpace [/Indexed /DeviceRGB 1 <ff000000ff00>] /BitsPerComponent 1 /Decode [1 0]",&[0x40]),Ok(vec![[0,255,0,255],[255,0,0,255]]));
    t.ok(4525,pixels("/Width 1 /Height 1 /ColorSpace [/Lab << /WhitePoint [0.9505 1 1.089] >>] /BitsPerComponent 8",&[255,128,128]).is_ok_and(|v|near(v[0],[255;4],3)));
    t.eq(
        4526,
        pixels(
            "/Width 4 /Height 4 /ColorSpace /DeviceGray /BitsPerComponent 8",
            &[255; 3],
        )
        .map(|v| (v[2], v[15])),
        Ok(([255; 4], [0, 0, 0, 255])),
    );
}
fn alpha(im: Image) -> Vec<u8> {
    im.pixels.iter().map(|p| p[3]).collect()
}
fn masks(t: &mut Checks) {
    t.eq(4527,image("/Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Mask [0 10 0 255 0 255]",&[5,200,9,50,0,0]).map(alpha),Ok(vec![0,255]));
    let pair = |data: &[u8], mask: &[u8], im: &str, d: &str| {
        fixture(
            &format!("{HEADER}{im}"),
            data,
            vec![(11, stream(&format!("{HEADER}{d}"), mask))],
        )
    };
    let matte = pair(
        &[164, 128, 91],
        &[128],
        "/Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask 11 0 R",
        "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Matte [0.5 0.5 0.5]",
    );
    t.ok(
        4528,
        matte.is_ok_and(|im| near(im.pixels[0], [200, 128, 54, 128], 1)),
    );
    let diff = pair(
        &[255, 0, 0, 0, 0, 255],
        &[0x50, 0xc0],
        "/Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Mask 11 0 R",
        "/Width 4 /Height 2 /ImageMask true /BitsPerComponent 1",
    );
    t.eq(
        4529,
        diff.map(|im| (im.width, im.height, im.pixels.last().copied(), alpha(im))),
        Ok((
            4,
            2,
            Some([0, 0, 255, 255]),
            vec![255, 0, 255, 0, 0, 0, 255, 255],
        )),
    );
    t.eq(
        4530,
        ["", " /Decode [1 0]"]
            .map(|d| image(&format!("/Width 8 /Height 1 /ImageMask true{d}"), &[0xa0]).map(alpha)),
        [
            Ok(vec![0, 255, 0, 255, 255, 255, 255, 255]),
            Ok(vec![255, 0, 255, 0, 0, 0, 0, 0]),
        ],
    );
    let pattern: Vec<_> = fax_pattern(true)
        .into_iter()
        .flat_map(|b| (0..8).map(move |i| b & (128 >> i) != 0))
        .collect();
    let ink = |i: Image, stencil| {
        i.pixels
            .iter()
            .map(|p| if stencil { p[3] == 255 } else { p[0] == 0 })
            .collect::<Vec<_>>()
    };
    t.eq(
        4531,
        image(&FAX.replace("72 >>", "72 /Rows 20 >>"), G4).map(|im| ink(im, false)),
        Ok(pattern.clone()),
    );
    t.eq(4532,image("/Width 72 /Height 20 /ImageMask true /Filter /CCF /DecodeParms << /K -1 /Columns 72 >>",G4).map(|im|ink(im,true)),Ok(pattern));
}

fn image_errors(t: &mut Checks) {
    let err = |s: &str| image(s, b"xx").err();
    t.eq(4533,[
        err("/Width 4 /Height 4 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /JPXDecode"),
        err("/Width 4 /Height 4 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /JBIG2Decode")
    ],[Some("JPEG 2000 image"),Some("JBIG2 image")]);
    let unknown =
        err("/Width 4 /Height 4 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /Bogus");
    // The public decoder uses error strings. Keep mixed or unknown errors
    // visible instead of silently assigning them the expected category.
    let category = |e: Option<&'static str>| {
        e.map(|s| match s {
            "Invalid or unsupported PDF stream" => s,
            s if s.starts_with("Unsupported") => "unsupported",
            s if s.starts_with("Invalid") || s.starts_with("Corrupt") => "corrupt",
            _ => s,
        })
    };
    t.eq(4534, category(unknown), Some("unsupported"));
    let invalid = [
        "/Width 0 /Height 4 /ColorSpace /DeviceGray /BitsPerComponent 8",
        "/Width 100000 /Height 100000 /ColorSpace /DeviceGray /BitsPerComponent 8",
        "/Width 4 /Height 4 /ColorSpace /DeviceGray /BitsPerComponent 3",
    ]
    .map(err);
    t.eq(4535, invalid.map(category), [Some("corrupt"); 3]);
    let none = fixture(
        &format!(
            "{HEADER}/Width 1 /Height 1 /ColorSpace [/Separation /None /DeviceGray 11 0 R] /BitsPerComponent 8"
        ),
        &[200],
        vec![(11, b"<< /FunctionType 2 /Domain [0 1] /N 1 >>".to_vec())],
    );
    t.eq(4536, none.map(alpha), Ok(vec![0]));
    // At this scale the automatic smoothing heuristic is off. Inspect
    // the node after placement to test the actual Interpolate attribute.
    let smoothing = |flag| {
        let data = stream(
            &format!(
                "{HEADER}/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Interpolate {flag}"
            ),
            [1],
        );
        let f = Pdf::open(doc("", vec![(10, data)])).unwrap();
        let mut cx = Engine::new(&f, &|_, _, _| None, &|| false);
        let mut frame = Frame::new(Value::Null, State::default(), Rect::new(0., 0., 200., 100.));
        frame.gs.m = Matrix::scale(20., 20.);
        frame.to_scene = Some(Matrix::ID);
        cx.image(&mut frame, 10);
        match &frame.nodes.first()?.op {
            Kind::Image(_, smooth) => Some(*smooth),
            _ => None,
        }
    };
    t.eq(
        4537,
        [false, true].map(smoothing),
        [Some(false), Some(true)],
    );
}
fn inline_images(t: &mut Checks) {
    let f = Pdf::open(doc("", vec![])).unwrap();
    let inline_image = |input: &[u8]| {
        let mut lex = Lexer::new(input);
        let mut left = 10000;
        assert_eq!(lex.next(), Some(&b"BI"[..]));
        let (d, raw) = inline(&mut lex, &mut left).unwrap();
        let mut cx = Engine::new(&f, &|_, _, _| None, &|| false);
        let fr = Frame::new(Value::Null, State::default(), Rect::new(0., 0., 200., 100.));
        cx.with_mask(&fr, &d, raw).map(|p| p.0)
    };
    t.eq(
        4538,
        inline_image(b"BI /W 2 /H 1 /CS /RGB /BPC 8 /F /AHx ID ff000000ff00> EI").map(|i| i.pixels),
        Ok(vec![[255, 0, 0, 255], [0, 255, 0, 255]]),
    );
    t.eq(
        4539,
        inline_image(b"BI /W 2 /H 1 /CS [/I /RGB 1 <ff0000 0000ff>] /BPC 8 /F /AHx ID 0001> EI")
            .map(|i| i.pixels),
        Ok(vec![[255, 0, 0, 255], [0, 0, 255, 255]]),
    );
    t.eq(
        4540,
        inline_image(b"BI /W 8 /H 1 /IM true /D [1 0] /F /AHx ID a0> EI").map(alpha),
        Ok(vec![255, 0, 255, 0, 0, 0, 0, 0]),
    );
    let mut left = 1000;
    let (d, _) = inline(
        &mut Lexer::new(b"/BPC 8 /F [/A85 /Fl] /CS /CMYK ID 0 EI"),
        &mut left,
    )
    .unwrap();
    t.eq(
        4541,
        (
            d.get("BitsPerComponent").int(),
            d.get("Filter")
                .array()
                .iter()
                .map(Value::name)
                .collect::<Vec<_>>(),
            d.get("ColorSpace").name(),
        ),
        (Some(8), vec!["ASCII85Decode", "FlateDecode"], "DeviceCMYK"),
    );
}
fn fuzz_images(t: &mut Checks) {
    let compressed = stored(&[0x1b, 0xc0, 0x6c, 0x40, 0xe4, 0x80]);
    let cases = [
        (FAX, G4),
        (DCT, JPEG),
        (
            "/Width 5 /Height 3 /ColorSpace [/Indexed /DeviceRGB 3 <ff000000ff000000ffffffff>] /BitsPerComponent 2 /Filter /FlateDecode",
            &compressed,
        ),
        (
            "/Width 4 /Height 3 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode /Mask [0 100 0 255 0 255]",
            b"ff00ff00ff00aa00bb00cc00dd00ee0011223344556677889900aabbccddeeff>",
        ),
        (
            "/Width 4 /Height 2 /ImageMask true /Filter /RunLengthDecode",
            &[1, 0xa0, 0x50, 128],
        ),
    ];
    let (mut data, mut dictionaries) = (true, true);
    for (i, (dict, raw)) in cases.into_iter().enumerate() {
        let full = format!("{HEADER}{dict}");
        data &= mutations(raw, |m| {
            let _ = std::hint::black_box(fixture(&full, m, vec![]));
        });
        if i >= 3 {
            continue;
        }
        let mut probe = |d: &str| {
            dictionaries &= std::panic::catch_unwind(|| {
                let _ = std::hint::black_box(fixture(d, raw, vec![]));
            })
            .is_ok();
        };
        for k in (0..=full.len()).step_by(7) {
            probe(&full[..k])
        }
        for k in (0..full.len()).step_by(5) {
            let mut s = full.clone();
            s.replace_range(k..k + 1, "%");
            probe(&s);
        }
    }
    t.ok(4546, data);
    t.ok(4547, dictionaries);
}
