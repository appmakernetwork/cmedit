//! Object, filter and function fixtures from PdfImageSpec. Document
//! numbers and byte streams are deliberately fixed, with no xref table.
use super::{Lexer, Pdf, object::Value, original_pdf::stream, stream as filters};
use crate::{
    original::Checks,
    vector::{Matrix, Rect},
};
type Objects = Vec<(usize, Vec<u8>)>;
pub(super) fn pdf_of(objects: Objects) -> Vec<u8> {
    let mut data = b"%PDF-1.7\n".to_vec();
    for (id, obj) in objects {
        data.extend(format!("{id} 0 obj\n").as_bytes());
        data.extend(obj);
        data.extend(b"\nendobj\n");
    }
    data.extend(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");
    data
}
pub(super) fn doc(page: &str, extra: Objects) -> Vec<u8> {
    let mut objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] {page} >>").into_bytes(),
        ),
    ];
    objects.extend(extra);
    pdf_of(objects)
}
pub(super) fn value(s: &str) -> Value {
    let mut l = Lexer::new(s.as_bytes());
    let token = l.next().unwrap();
    let mut budget = 100_000;
    l.value(token, &mut budget, 0, true).unwrap()
}
pub(super) fn stored(data: &[u8]) -> Vec<u8> {
    let mut v = vec![120, 1, 1];
    let n = u16::try_from(data.len()).unwrap();
    v.extend(n.to_le_bytes());
    v.extend((!n).to_le_bytes());
    v.extend(data);
    let (mut a, mut b) = (1u32, 0u32);
    for x in data {
        a = (a + *x as u32) % 65521;
        b = (b + a) % 65521;
    }
    v.extend(((b << 16) | a).to_be_bytes());
    v
}
fn objects(t: &mut Checks) {
    let content = "q 1 0 0 1 5 5 cm Q";
    let bytes = doc(
        "/CropBox [10 -5 300 90] /Rotate 450 /Contents 10 0 R",
        vec![(10, stream("", content))],
    );
    let f = Pdf::open(bytes.clone()).unwrap();
    t.eq(4409, f.len(), 1);
    t.ok(4410, Pdf::open(b"hello".to_vec()).is_err());
    let mut encrypted = pdf_of(vec![(1, b"<< /Type /Catalog >>".to_vec())]);
    encrypted.extend(b"trailer << /Root 1 0 R /Encrypt 5 0 R >>");
    t.ok(
        4411,
        Pdf::open(encrypted).is_err_and(|s| s.to_ascii_lowercase().starts_with("encrypted")),
    );
    let page = &f.pages[0];
    let media = Rect::new(0., 0., 200., 100.);
    t.eq(
        4412,
        f.field(f.lookup(page.id), "MediaBox").rect(),
        Some(media),
    );
    t.eq(
        4413,
        page.size.map(page.to_scene.inverse().unwrap()),
        Rect::new(10., 0., 190., 90.),
    );
    let Matrix(a, b, c, d, _, _) = page.to_scene;
    t.eq(4414, [a, b, c, d], [0., 1., 1., 0.]);
    let mut fuel = super::MAX_STREAM;
    let streams = f
        .contents(0)
        .into_iter()
        .flat_map(|id| f.stream(id, &mut fuel).unwrap().into_owned())
        .collect::<Vec<_>>();
    t.eq(4415, streams, content.as_bytes());
    let other = Pdf::open(doc("/Rotate 45 /CropBox [500 500 600 600]", vec![])).unwrap();
    let p = &other.pages[0];
    t.eq(4416, p.to_scene, Matrix(1., 0., 0., -1., 0., 100.));
    t.eq(4417, p.size.map(p.to_scene.inverse().unwrap()), media);
    t.eq(
        4418,
        value("[1 2 3 4 5 6]").matrix(),
        Matrix(1., 2., 3., 4., 5., 6.),
    );
    t.eq(4419, value("[1 2 3]").nums::<6>(), None);
    t.eq(
        4420,
        value("[10 20 0 5]").rect(),
        Some(Rect::new(0., 5., 10., 15.)),
    );
    let pages = super::read(&bytes).unwrap().pages.unwrap();
    t.ok(
        4422,
        pages.count() == 1
            && pages.size(0) == Some(page.size)
            && !matches!(f.lookup(page.id).get("MediaBox"), Value::Null),
    );
    t.eq(4423, pages.size(1), None);
}

pub(super) const G3: &[u8] = include_bytes!("../data/pdf_image/g3");
pub(super) const G32: &[u8] = include_bytes!("../data/pdf_image/g32d");
pub(super) const G4: &[u8] = include_bytes!("../data/pdf_image/g4");
pub(super) fn fax_pattern(black: bool) -> Vec<u8> {
    let mut packed = vec![];
    for y in 0..20i32 {
        for byte in 0..9 {
            packed.push((byte * 8..byte * 8 + 8i32).fold(0u8, |a, x| {
                let ink = (x - 30).pow(2) + (y - 10).pow(2) < 64
                    || x % 17 == 3
                    || (y == 2 && x > 40)
                    || (x > 60 && y % 3 == 0);
                (a << 1) | u8::from(ink == black)
            }));
        }
    }
    packed
}
fn decode(dict: &str, raw: &[u8], image: bool) -> super::Result<Vec<u8>> {
    let f = Pdf::open(doc("", vec![(10, stream(dict, raw))]))?;
    let mut fuel = super::MAX_STREAM;
    filters::decode(
        &f,
        f.lookup(10),
        f.raw(10).unwrap(),
        &mut fuel,
        image,
        &|| false,
    )
    .map(|v| v.into_owned())
}
fn streams(t: &mut Checks) {
    let f = Pdf::open(doc(
        "",
        vec![(
            10,
            stream("/Filter [/ASCIIHexDecode /DCTDecode]", "414243>"),
        )],
    ))
    .unwrap();
    let mut fuel = super::MAX_STREAM;
    let bytes = filters::decode(
        &f,
        f.lookup(10),
        f.raw(10).unwrap(),
        &mut fuel,
        true,
        &|| false,
    )
    .unwrap();
    let last = filters::filters(&f, f.lookup(10)).last().map(|(k, _)| *k);
    t.eq(
        4434,
        (bytes.as_ref(), last),
        (&b"ABC"[..], Some("DCTDecode")),
    );
    const EARLY: &[u8] = include_bytes!("../data/pdf_image/early1.lzw");
    let compressed = stored(b"abc");
    // Rust dispatches filter aliases directly. Check the actual prefix
    // output for each pair, including the codecs and unrecognised filter.
    let cases: [(&str, &str, &[u8]); 8] = [
        ("AHx", "ASCIIHexDecode", b"4142>"),
        ("A85", "ASCII85Decode", b"z~>"),
        ("LZW", "LZWDecode", EARLY),
        ("Fl", "FlateDecode", &compressed),
        ("RL", "RunLengthDecode", &[0, 42, 128]),
        ("CCF", "CCITTFaxDecode", G4),
        (
            "DCT",
            "DCTDecode",
            include_bytes!("../data/pdf_image/cmyk.jpg"),
        ),
        ("Other", "Other", b"abc"),
    ];
    let mismatched = cases
        .into_iter()
        .filter_map(|(short, long, input)| {
            let s = decode(&format!("/Filter /{short}"), input, true);
            let l = decode(&format!("/Filter /{long}"), input, true);
            (s != l || (short == "Other") != s.is_err()).then_some(short)
        })
        .collect::<Vec<_>>();
    t.eq(4435, mismatched, Vec::<&str>::new());
    let rows: Vec<u8> = (0..5)
        .flat_map(|y| (0..18).map(move |x| (x * 7 + y * 13) as u8))
        .collect();
    let mut sub = vec![];
    for row in rows.as_chunks::<18>().0 {
        sub.push(1);
        for (i, v) in row.iter().enumerate() {
            sub.push(v.wrapping_sub(if i < 3 { 0 } else { row[i - 3] }))
        }
    }
    t.eq(
        4436,
        decode(
            "/Filter /FlateDecode /DecodeParms << /Predictor 11 /Colors 3 /Columns 6 >>",
            &stored(&sub),
            false,
        ),
        Ok(rows),
    );
    let plain: Vec<u8> = (0..=3000).map(|i| ((i * i + i / 3) % 251) as u8).collect();
    t.eq(
        4437,
        decode("/Filter /LZWDecode", EARLY, false),
        Ok(plain.clone()),
    );
    t.eq(
        4438,
        decode(
            "/Filter /LZWDecode /DecodeParms << /EarlyChange 0 >>",
            include_bytes!("../data/pdf_image/early0.lzw"),
            false,
        ),
        Ok(plain),
    );
    t.eq(
        4439,
        decode(
            "/Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 72 /Rows 20 >>",
            G4,
            false,
        ),
        Ok(fax_pattern(false)),
    );
}
pub(crate) fn run(t: &mut Checks) {
    objects(t);
    streams(t);
}

// Reproduce every truncation (including the complete stream), then flip
// every third bit, MSB first. Parse errors are ordinary outcomes. A panic
// in any call fails the single original fuzz assertion.
pub(in crate::formats) fn mutations(bytes: &[u8], mut run: impl FnMut(&[u8])) -> bool {
    let mut ok = true;
    let mut probe = |b: &[u8]| {
        ok &= std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(b))).is_ok();
    };
    for i in 0..=bytes.len() {
        probe(&bytes[..i]);
    }
    let mut v = bytes.to_vec();
    for i in (0..8 * bytes.len()).step_by(3) {
        let mask = 128 >> (i % 8);
        v[i / 8] ^= mask;
        probe(&v);
        v[i / 8] ^= mask;
    }
    ok
}
