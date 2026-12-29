//! Original JPEG pixel fingerprints, EXIF orientation and scan limits.
use super::{Checks, Scratch, images::fingerprint};
use crate::formats::image::{self, Image, jpeg_dimensions as dims, jpeg_samples, jpeg_scaled};
// Spec.decodeImage is the display decoder. The raw JPEG and document
// interfaces below still have their stricter error contracts.
fn read(bytes: &[u8]) -> Result<Image, &'static str> {
    image::read_for_view(bytes, &|| false).map(|v| v.image)
}

macro_rules! jpeg {
    ($name:ident) => {
        include_bytes!(concat!("../fixtures/images/", stringify!($name), ".jpg")).as_slice()
    };
}
const BASE: &[u8] = jpeg!(jpegColour420);
const GRAY: &[u8] = jpeg!(jpegGray8);
const PROG: &[u8] = jpeg!(jpegProgressive);
const RESTART: &[u8] = jpeg!(jpegRestart);
const RGB: &[u8] = jpeg!(jpegRgb);
const YCCK: &[u8] = jpeg!(jpegYcck420);
const ADOBE: &[u8] = b"\xff\xee\0\x0eAdobe\0d\0\0\0\0\0";
fn size(im: &Image) -> (usize, usize) {
    (im.width, im.height)
}
fn offset(b: &[u8], marker: u8) -> usize {
    b.windows(2).position(|w| w == [255, marker]).unwrap()
}
fn insert(b: &[u8], i: usize, s: &[u8]) -> Vec<u8> {
    [&b[..i], s, &b[i..]].concat()
}
fn hashes(t: &mut Checks) {
    let gray = read(GRAY).unwrap();
    t.eq(554, size(&gray), (32, 24));
    t.eq(555, gray.kind, "JPEG");
    let [r, g, b, a] = gray.pixels[4 * 32 + 4];
    t.ok(556, r == g && g == b && a == 255);
    t.eq(557, gray.pixels[4 * 32 + 4], [76, 76, 76, 255]);
    t.eq(558, gray.pixels[6 * 32 + 12], [150, 150, 150, 255]);
    t.eq(559, gray.pixels[23 * 32 + 31], [0, 0, 0, 255]);
    let img = read(BASE).unwrap();
    t.eq(560, size(&img), (32, 24));
    for (i, (x, y, p)) in [
        (0, 0, [254, 0, 0, 255]),
        (4, 4, [251, 2, 0, 255]),
        (12, 6, [1, 255, 0, 255]),
        (20, 12, [157, 121, 121, 255]),
        (31, 23, [1, 0, 0, 255]),
        (28, 9, [255; 4]),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(561 + i, img.pixels[32 * y + x], p)
    }
    t.ok(
        567,
        img.pixels.len() == 768 && img.pixels.iter().all(|p| p[3] == 255),
    );
    t.ok(568, read(&BASE[..120]).is_err());
    t.ok(
        569,
        BASE[2..6] == [255, 224, 0, 16]
            && RGB[2..6] == [255, 238, 0, 14]
            && YCCK[2..6] == [255, 238, 0, 14]
            && YCCK[17] == 2
            && YCCK[18..20] == [255, 219],
    );
    let mut dup = BASE.to_vec();
    for k in 0..3 {
        dup[offset(BASE, 0xc0) + 10 + 3 * k] = 1;
        dup[offset(BASE, 0xda) + 5 + 2 * k] = 1;
    }
    let mut t1 = YCCK.to_vec();
    t1[17] = 1;
    let ycck = insert(YCCK, 2, ADOBE);
    let cmyk = insert(YCCK, 18, ADOBE);
    let no_adobe = [&RGB[..2], &RGB[18..]].concat();
    let jfif = insert(BASE, 20, ADOBE);
    let rgb_jfif = insert(&no_adobe, 2, &BASE[2..20]);
    for (i, (src, hash)) in [
        (GRAY, 0x22fbd3b5b530fbcb),
        (BASE, 0xbc9c74907c3faa09),
        (PROG, 0x813f6e121305bf7e),
        (RESTART, 0x813f6e121305bf7e),
        (jpeg!(jpegProgRst), 0x8ba7832a8895087a),
        (&dup, 0xbc9c74907c3faa09),
        (&t1, 0xb856da68f65f9221),
        (&ycck, 0xb856da68f65f9221),
        (&cmyk, 0xf809163ac3a8d976),
        (jpeg!(jpegH2V1), 0xd0cc6edb9ec93909),
        (jpeg!(jpegH1V2), 0xd08670197e29c05b),
        (jpeg!(jpegBox3x2), 0xaf16f4d23eff6871),
        (RGB, 0x58ee189b1e8b00f0),
        (YCCK, 0xb856da68f65f9221),
        (&jfif, 0xbc9c74907c3faa09),
        (&no_adobe, 0x58ee189b1e8b00f0),
        (&rgb_jfif, 0x19604d057a238ab0),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(570 + i, read(src).as_ref().map(fingerprint), Ok(hash))
    }
    #[rustfmt::skip]
    let scales = [
    (jpeg!(jpegGray8), [(16, 12, 0xa43c65e795946c75), (8, 6, 0xb20ee005bfb1c401), (4, 3, 0x60dfa394aab49633)]),
    (jpeg!(jpegColour420), [(16, 12, 0xdb7e5c563f56f019), (8, 6, 0x1e4529d702a0bcc9), (4, 3, 0x8043309ea364b658)]),
    (jpeg!(jpegYcc444), [(10, 7, 0xceb302e4441f4802), (5, 4, 0x32fc9cf3f9ff6224), (3, 2, 0xcfc672a76abe6494)]),
    (jpeg!(jpegProgressive), [(16, 12, 0x50ddf2fbbc9748aa), (8, 6, 0x70aadf8ac817f531), (4, 3, 0x29bce4b4be374501)]),
    (jpeg!(jpegRestart), [(16, 12, 0x50ddf2fbbc9748aa), (8, 6, 0x70aadf8ac817f531), (4, 3, 0x29bce4b4be374501)]),
    (jpeg!(jpegProgRst), [(10, 7, 0xc598ff1c614397f1), (5, 4, 0x53675f090dc18223), (3, 2, 0xc21745cd4d40b28f)]),
    (jpeg!(jpegH2V1), [(10, 7, 0xd5b167bbb9385722), (5, 4, 0xe5af40bdec7962da), (3, 2, 0xa81d99ee3464546f)]),
    (jpeg!(jpegH1V2), [(10, 7, 0x8f34b48e384f16f1), (5, 4, 0x21c5920ccbbcb364), (3, 2, 0xb4872c5154160305)]),
    (jpeg!(jpegBox3x2), [(10, 7, 0x166f0b6d8a3241c4), (5, 4, 0x39b11ea49fd26b72), (3, 2, 0xda01445700cb4835)]),
    (jpeg!(jpegRgb), [(10, 7, 0x35dddae2c29efd96), (5, 4, 0x9c0c5bdb0652f650), (3, 2, 0x06bcba1b88969f2d)]),
    (jpeg!(jpegYcck420), [(10, 7, 0x607de7b91fd6d63b), (5, 4, 0x4ffeda887d003a07), (3, 2, 0x4e0f09595bf3763d)]),
    (&cmyk, [(10, 7, 0x615358af81212618), (5, 4, 0xb28336f1256c5d82), (3, 2, 0x1724cfd14288ccbb)]),
    ];
    for (i, (src, expected)) in scales.into_iter().enumerate() {
        for (j, want) in expected.into_iter().enumerate() {
            let im = jpeg_scaled(src, 2 << j, &|| false).unwrap();
            t.eq(
                587 + 4 * i + j,
                (im.width, im.height, fingerprint(&im)),
                want,
            );
        }
        t.ok(
            590 + 4 * i,
            jpeg_scaled(src, 1, &|| false).map(|i| i.pixels) == read(src).map(|i| i.pixels),
        );
    }
    t.ok(
        635,
        [0, 3, 16]
            .iter()
            .all(|&d| jpeg_scaled(BASE, d, &|| false).is_err()),
    );
    t.eq(636, dims(BASE), Some((32, 24)));
    t.eq(637, dims(&many(6300, 6300, 1)), Some((6300, 6300)));
    t.eq(638, dims(b"\x89PNG"), None);
    let samples = jpeg_samples(&no_adobe, None).unwrap().3;
    let im = read(&no_adobe).unwrap();
    t.ok(
        699,
        samples
            .iter()
            .copied()
            .eq(im.pixels.iter().flat_map(|p| p[..3].iter().copied())),
    );
}

fn segment(marker: u8, data: &[u8]) -> Vec<u8> {
    let mut s = vec![255, marker];
    s.extend(((data.len() + 2) as u16).to_be_bytes());
    s.extend(data);
    s
}
fn exif(big: bool, entries: &[(u16, u16, u32, u16)]) -> Vec<u8> {
    let short = |v: u16| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let long = |v: u32| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let mut s = b"Exif\0\0".to_vec();
    s.extend(if big { b"MM" } else { b"II" });
    s.extend(short(42));
    s.extend(long(8));
    s.extend(short(entries.len() as u16));
    for &(tag, ty, count, v) in entries {
        s.extend(short(tag));
        s.extend(short(ty));
        s.extend(long(count));
        s.extend(short(v));
        s.extend([0; 2]);
    }
    s.extend([0; 4]);
    segment(0xe1, &s)
}
fn tag(big: bool, o: u8) -> Vec<u8> {
    exif(big, &[(0x10f, 2, 4, 0x4361), (0x112, 3, 1, o.into())])
}
fn upright(o: u8, src: &Image, got: &Image) -> bool {
    let (w, h) = size(src);
    let (ow, oh) = if o >= 5 { (h, w) } else { (w, h) };
    size(got) == (ow, oh)
        && (0..oh).all(|y| {
            (0..ow).all(|x| {
                let (sx, sy) = match o {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    4 => (x, h - 1 - y),
                    5 => (y, x),
                    6 => (y, h - 1 - x),
                    7 => (w - 1 - y, h - 1 - x),
                    8 => (w - 1 - y, x),
                    _ => (x, y),
                };
                src.pixels[sy * w + sx] == got.pixels[y * ow + x]
            })
        })
}
fn orientations(t: &mut Checks) {
    let img = read(BASE).unwrap();
    // jpegOrientation is a header hint with identity as its fallback.
    let orient = |b: &[u8]| Ok::<_, &'static str>(image::jpeg_orientation(b));
    let tagged = |s: &[u8]| insert(BASE, 2, s);
    for o in 1..=8u8 {
        for big in [false, true] {
            let id = 639 + 6 * (o as usize - 1) + 3 * usize::from(big);
            let b = tagged(&tag(big, o));
            t.eq(id, orient(&b), Ok(o));
            t.eq(
                id + 1,
                dims(&b),
                Some(if o >= 5 { (24, 32) } else { (32, 24) }),
            );
            t.ok(id + 2, read(&b).is_ok_and(|got| upright(o, &img, &got)));
        }
    }
    let six = tagged(&tag(false, 6));
    let half = jpeg_scaled(BASE, 2, &|| false).unwrap();
    t.ok(
        687,
        upright(6, &half, &jpeg_scaled(&six, 2, &|| false).unwrap()),
    );
    let stored = image::jpeg_stored(&six, 2, &|| false).unwrap();
    t.ok(
        688,
        image::metadata(&six).map(|(w, h, _)| (w, h)) == Ok((32, 24))
            && size(&stored) == size(&half)
            && stored.pixels == half.pixels,
    );
    t.ok(
        689,
        jpeg_samples(&six, None).map(|v| v.3) == jpeg_samples(BASE, None).map(|v| v.3),
    );
    let src = exif(false, &[(0x112, 3, 1, 6)]);
    t.eq(
        690,
        [
            BASE.to_vec(),
            tagged(&tag(false, 0)),
            tagged(&tag(true, 9)),
            tagged(&exif(false, &[(0x112, 4, 1, 6)])),
            tagged(&exif(false, &[(0x112, 3, 2, 6)])),
            tagged(&segment(0xe1, b"Exif\0\0II*\0\xf0\0\0\0")),
            tagged(&segment(
                0xe1,
                b"Exif\0\0II*\0\x08\0\0\0\x88\x13\x12\x01\x03\0",
            )),
            tagged(&segment(
                0xe1,
                &[b"Exif\0\0".as_slice(), &src[12..]].concat(),
            )),
        ]
        .map(|b| orient(&b)),
        [Ok(1); 8],
    );
    t.eq(
        691,
        [
            tagged(
                &[
                    segment(0xe1, b"http://ns.adobe.com/xap/1.0/\0<"),
                    tag(false, 8),
                ]
                .concat(),
            ),
            tagged(&[tag(true, 3), tag(false, 6)].concat()),
            insert(BASE, 20, &tag(false, 5)),
        ]
        .map(|b| orient(&b)),
        [Ok(8), Ok(3), Ok(5)],
    );
    t.eq(692, orient(&six[..30]), Ok(1));
}
fn frame(w: u16, h: u16, progressive: bool) -> Vec<u8> {
    let mut out = vec![255, 216];
    let mut q = [1; 65];
    q[0] = 0;
    out.extend(segment(0xdb, &q));
    let [a, b] = h.to_be_bytes();
    let [c, d] = w.to_be_bytes();
    out.extend(segment(
        if progressive { 0xc2 } else { 0xc0 },
        &[8, a, b, c, d, 1, 1, 0x11, 0],
    ));
    for tc in [0, 16] {
        let mut body = [0; 18];
        body[0] = tc;
        body[1] = 1;
        out.extend(segment(0xc4, &body))
    }
    out.extend(segment(
        0xda,
        &[1, 1, 0, 0, if progressive { 0 } else { 63 }, 0],
    ));
    out
}
fn many(w: u16, h: u16, k: usize) -> Vec<u8> {
    let mut out = frame(w, h, true);
    out.extend(segment(0xda, &[1, 1, 0, 1, 63, 0]).repeat(k));
    out.extend([255, 217]);
    out
}
fn blank(w: u16, h: u16) -> Vec<u8> {
    let mut out = frame(w, h, false);
    out.extend([255, 217]);
    out
}
fn shared(n: u8) -> Vec<u8> {
    let mut out = vec![255, 216];
    let mut q = [4; 65];
    q[0] = 0;
    out.extend(segment(0xdb, &q));
    out.extend(segment(
        0xc0,
        &[&[8, 0, 48, 0, 64, 4][..], &[1, 0x11, 0].repeat(4)].concat(),
    ));
    for tc in [0, 16] {
        let mut body = [0; 18];
        body[0] = tc;
        body[1] = 1;
        body[17] = if tc == 0 { 2 } else { 1 };
        out.extend(segment(0xc4, &body))
    }
    out.extend(segment(
        0xda,
        &[&[n][..], &[1, 0].repeat(n as usize), &[0, 63, 0]].concat(),
    ));
    out.extend([0x5a, 0x3c, 0x96, 0x0f, 0xc3].repeat(120));
    out.extend([255, 217]);
    out
}
#[test]
fn jpeg_recovery_preserves_safety_and_matches_the_reference_raster() {
    // RGBA hash from the standalone Haskell decoder, independently of
    // the selector-count comparison between these two inputs.
    for n in [4, 255] {
        let bytes = shared(n);
        assert!(image::read(&bytes).is_err());
        let result = image::read_for_view(&bytes, &|| false).unwrap();
        assert!(result.warning.is_some());
        assert_eq!(fingerprint(&result.image), 0x8d08dafc3f812faf);
        assert!(image::read_for_view(&bytes[..bytes.len() - 2], &|| false).is_err());
    }
    let empty = blank(32, 16);
    assert!(jpeg_scaled(&empty, 1, &|| false).is_err());
    assert!(jpeg_samples(&empty, None).is_err());
    assert!(image::read_for_view(&empty, &|| true).is_err());
    let decoded = image::read_for_view(&empty, &|| false).unwrap();
    assert!(decoded.warning.is_some());
    assert!(
        decoded
            .image
            .pixels
            .iter()
            .all(|&p| p == [128, 128, 128, 255])
    );
    let src = Scratch::new();
    let path = src.file("incomplete.jpg", &empty);
    let doc = crate::file::open_checked(&path, false, true, None).unwrap();
    assert_eq!(doc.image_warning, decoded.warning);
    let valid = image::read_for_view(BASE, &|| false).unwrap();
    assert!(valid.warning.is_none());
    assert_eq!(valid.image.pixels, image::read(BASE).unwrap().pixels);
    let mut ambiguous = BASE.to_vec();
    let sos = offset(BASE, 0xda);
    ambiguous.truncate(
        sos + 2 + u16::from_be_bytes(BASE[sos + 2..sos + 4].try_into().unwrap()) as usize,
    );
    ambiguous.extend([255, 217]);
    assert!(image::read_for_view(&ambiguous, &|| false).is_err());
}

fn limits(t: &mut Checks) {
    let big = blank(6400, 6400);
    let img = read(&big);
    t.eq(693, img.as_ref().map(size), Ok((3200, 3200)));
    t.eq(
        694,
        img.map(|im| [im.pixels[0], im.pixels[3199 * 3200 + 3199]]),
        Ok([[128, 128, 128, 255]; 2]),
    );
    let limit = "JPEG exceeds dimension or pixel limit";
    t.eq(695, jpeg_scaled(&big, 1, &|| false).err(), Some(limit));
    t.eq(
        696,
        read(&blank(24000, 64)).as_ref().map(size),
        Ok((12000, 32)),
    );
    t.eq(697, read(&blank(13000, 13000)).err(), Some(limit));
    let prog = many(6400, 6400, 1);
    t.ok(
        698,
        read(&prog).err() == Some(limit)
            && [2, 4, 8]
                .into_iter()
                .all(|d| jpeg_scaled(&prog, d, &|| false).is_err()),
    );
    let mut b = BASE.to_vec();
    b[offset(BASE, 0xc0) + 4] = 12;
    t.ok(700, read(&b).err().is_some_and(|s| s.contains("precision")));
    let a = read(&shared(4)).map(|im| im.pixels);
    let b = read(&shared(255)).map(|im| im.pixels);
    t.eq(701, &b, &a);
    t.eq(702, a.map(|_| ()), Ok(()));
    let reason = |data: Vec<u8>, want: &'static str| {
        read(&data)
            .err()
            .map(|e| if e.contains(want) { want } else { e })
    };
    t.eq(703, reason(many(16, 16, 1000), "scans"), Some("scans"));
    t.eq(704, read(&many(16, 16, 999)).map(|_| ()), Ok(()));
    t.eq(
        705,
        reason(many(8000, 4000, 100), "work limit"),
        Some("work limit"),
    );
    t.eq(706, image::jpeg_cost_hint(BASE), Some((32 * 24, 1)));
    t.ok(
        707,
        image::jpeg_cost_hint(PROG).is_some_and(|(_, scans)| scans > 1),
    );
    t.eq(
        708,
        image::jpeg_cost_hint(&many(6300, 6300, 1)).map(|h| h.0),
        Some(6300 * 6300),
    );
    let tmp = Scratch::new();
    let async_load = |s: &[u8]| crate::app::asynchronous(&tmp.file("a.jpg", s));
    let mut padded = BASE.to_vec();
    padded.resize(65536, 0);
    t.ok(
        709,
        !async_load(BASE) && !async_load(&padded) && {
            padded.push(0);
            async_load(&padded)
        },
    );
    t.ok(710, async_load(&many(6300, 6300, 1)));
    t.ok(711, async_load(PROG));
}
fn trailing(t: &mut Checks) {
    let dqt = segment(0xdb, &[&[0][..], &[2; 64]].concat());
    let pixels = |b: &[u8]| read(b).ok().map(|im| im.pixels);
    t.ok(
        712,
        [BASE, RESTART].iter().all(|s| s.ends_with(&[255, 217])),
    );
    for (b, id) in [(BASE, 713), (RESTART, 717)] {
        let base = pixels(b);
        let before = |s: &[u8]| insert(b, b.len() - 2, s);
        let sos = offset(b, 0xda);
        let len = u16::from_be_bytes(b[sos + 2..sos + 4].try_into().unwrap()) as usize;
        let mut scan = b[sos..b.len() - 2].to_vec();
        scan[1 + len] = 1;
        t.ok(id, pixels(&before(&dqt)) == base);
        t.ok(if id == 713 { 714 } else { 719 }, base.is_some());
        t.ok(
            if id == 713 { 716 } else { 718 },
            base.is_some() && pixels(&before(&scan)) != base,
        );
        if id == 713 {
            t.ok(720, pixels(&[b, &dqt, &scan].concat()) == base)
        }
    }
    let a = offset(PROG, 0xda) + 2;
    let second = a + offset(&PROG[a..], 0xda);
    t.ok(715, pixels(&insert(PROG, second, &dqt)) == pixels(PROG));
    let streamed = image::original_bands::with_cores(1, || read(jpeg!(interleaved)));
    let whole = image::original_bands::with_cores(4, || read(jpeg!(separate)));
    let decoded = |im: &Image| (im.width, im.height, fingerprint(im));
    t.eq(721, streamed.as_ref().map(size), Ok((512, 512)));
    t.eq(
        723,
        whole.as_ref().map(decoded),
        streamed.as_ref().map(decoded),
    );
}

pub(super) fn run(t: &mut Checks) {
    hashes(t);
    orientations(t);
    limits(t);
    trailing(t)
}
