//! The JPEG fingerprints and small coefficient streams are CMeDit's own
//! examples from test/Spec.hs. They exercise complete decoded rasters.
use cmedit_rs::formats::image::{self, Image, jpeg_dimensions, jpeg_scaled, read};
const COLOUR: &[u8] = include_bytes!("fixtures/images/jpegColour420.jpg");
const RGB: &[u8] = include_bytes!("fixtures/images/jpegRgb.jpg");
const YCCK: &[u8] = include_bytes!("fixtures/images/jpegYcck420.jpg");
const ADOBE: &[u8] = b"\xff\xee\0\x0eAdobe\0d\0\0\0\0\0";

fn fingerprint(im: &Image) -> u64 {
    im.pixels
        .as_flattened()
        .iter()
        .fold(14695981039346656037u64, |h, b| {
            (h ^ *b as u64).wrapping_mul(1099511628211)
        })
}
fn check(bytes: &[u8], hashes: [u64; 4]) {
    let full = read(bytes).unwrap();
    assert_eq!(jpeg_dimensions(bytes), Some((full.width, full.height)));
    for (den, expected) in [1, 2, 4, 8].into_iter().zip(hashes) {
        let reduced = jpeg_scaled(bytes, den, &|| false).unwrap();
        assert_eq!(
            (reduced.width, reduced.height),
            (full.width.div_ceil(den), full.height.div_ceil(den))
        );
        if den == 1 {
            assert_eq!(full.pixels, reduced.pixels);
        }
        if expected != 0 {
            assert_eq!(fingerprint(&reduced), expected, "scale 1/{den}");
        }
    }
}

#[test]
fn all_four_scales_match_original_fixture_bytes() {
    macro_rules! fixture {
        ($file:literal,$full:literal,$half:literal,$quarter:literal,$eighth:literal) => {
            check(
                include_bytes!(concat!("fixtures/images/", $file, ".jpg")),
                [$full, $half, $quarter, $eighth],
            )
        };
    }
    fixture!(
        "jpegGray8",
        0x22fbd3b5b530fbcb,
        0xa43c65e795946c75,
        0xb20ee005bfb1c401,
        0x60dfa394aab49633
    );
    fixture!(
        "jpegColour420",
        0xbc9c74907c3faa09,
        0xdb7e5c563f56f019,
        0x1e4529d702a0bcc9,
        0x8043309ea364b658
    );
    fixture!(
        "jpegYcc444",
        0,
        0xceb302e4441f4802,
        0x32fc9cf3f9ff6224,
        0xcfc672a76abe6494
    );
    fixture!(
        "jpegProgressive",
        0x813f6e121305bf7e,
        0x50ddf2fbbc9748aa,
        0x70aadf8ac817f531,
        0x29bce4b4be374501
    );
    fixture!(
        "jpegRestart",
        0x813f6e121305bf7e,
        0x50ddf2fbbc9748aa,
        0x70aadf8ac817f531,
        0x29bce4b4be374501
    );
    fixture!(
        "jpegProgRst",
        0x8ba7832a8895087a,
        0xc598ff1c614397f1,
        0x53675f090dc18223,
        0xc21745cd4d40b28f
    );
    fixture!(
        "jpegH2V1",
        0xd0cc6edb9ec93909,
        0xd5b167bbb9385722,
        0xe5af40bdec7962da,
        0xa81d99ee3464546f
    );
    fixture!(
        "jpegH1V2",
        0xd08670197e29c05b,
        0x8f34b48e384f16f1,
        0x21c5920ccbbcb364,
        0xb4872c5154160305
    );
    fixture!(
        "jpegBox3x2",
        0xaf16f4d23eff6871,
        0x166f0b6d8a3241c4,
        0x39b11ea49fd26b72,
        0xda01445700cb4835
    );
    fixture!(
        "jpegRgb",
        0x58ee189b1e8b00f0,
        0x35dddae2c29efd96,
        0x9c0c5bdb0652f650,
        0x06bcba1b88969f2d
    );
    fixture!(
        "jpegYcck420",
        0xb856da68f65f9221,
        0x607de7b91fd6d63b,
        0x4ffeda887d003a07,
        0x4e0f09595bf3763d
    );
    check(
        &[&YCCK[..18], ADOBE, &YCCK[18..]].concat(),
        [
            0xf809163ac3a8d976,
            0x615358af81212618,
            0xb28336f1256c5d82,
            0x1724cfd14288ccbb,
        ],
    );
}

#[test]
fn repeated_components_and_last_adobe_marker_follow_the_reference() {
    let mut repeated = COLOUR.to_vec();
    for (marker, offset, stride) in [(0xc0, 10, 3), (0xda, 5, 2)] {
        let start = repeated
            .windows(2)
            .position(|b| b == [255, marker])
            .unwrap();
        for component in 0..3 {
            repeated[start + offset + stride * component] = 1;
        }
    }
    let base = read(COLOUR).unwrap();
    assert_eq!(read(&repeated).unwrap().pixels, base.pixels);
    let mut t1 = YCCK.to_vec();
    t1[17] = 1;
    let cases = [
        (t1, 0xb856da68f65f9221),
        ([&YCCK[..2], ADOBE, &YCCK[2..]].concat(), 0xb856da68f65f9221),
        (
            [&COLOUR[..20], ADOBE, &COLOUR[20..]].concat(),
            0xbc9c74907c3faa09,
        ),
        ([&RGB[..2], &RGB[18..]].concat(), 0x58ee189b1e8b00f0),
        (
            [&RGB[..2], &COLOUR[2..20], &RGB[18..]].concat(),
            0x19604d057a238ab0,
        ),
    ];
    for (bytes, hash) in cases {
        assert_eq!(fingerprint(&read(&bytes).unwrap()), hash);
    }
}

fn exif(o: u16, big: bool, ty: u16, count: u32) -> Vec<u8> {
    let word = |n: u16| {
        if big {
            n.to_be_bytes()
        } else {
            n.to_le_bytes()
        }
    };
    let wide = |n: u32| {
        if big {
            n.to_be_bytes()
        } else {
            n.to_le_bytes()
        }
    };
    let mut segment = b"\xff\xe1\0\x22Exif\0\0".to_vec();
    segment.extend(if big { b"MM" } else { b"II" });
    segment.extend(word(42));
    segment.extend(wide(8));
    segment.extend(word(1));
    segment.extend(word(0x112));
    segment.extend(word(ty));
    segment.extend(wide(count));
    segment.extend(word(o));
    segment.extend([0; 6]);
    segment
}
#[test]
fn orient_upright_after_scaling_but_leave_word_and_pdf_sources_as_stored() {
    let tagged = |segment: &[u8]| [&COLOUR[..2], segment, &COLOUR[2..]].concat();
    for big in [false, true] {
        for o in 1..=8 {
            let bytes = tagged(&exif(o, big, 3, 1));
            assert_eq!(
                jpeg_dimensions(&bytes),
                Some(if o >= 5 { (24, 32) } else { (32, 24) })
            );
            for den in [1, 2, 4, 8] {
                let src = jpeg_scaled(COLOUR, den, &|| false).unwrap();
                let stored = image::jpeg_stored(&bytes, den, &|| false).unwrap();
                assert_eq!(src.pixels, stored.pixels);
                let upright = jpeg_scaled(&bytes, den, &|| false).unwrap();
                let (w, h) = (src.width, src.height);
                for y in 0..upright.height {
                    for x in 0..upright.width {
                        let (u, v) = match o {
                            2 => (w - 1 - x, y),
                            3 => (w - 1 - x, h - 1 - y),
                            4 => (x, h - 1 - y),
                            5 => (y, x),
                            6 => (y, h - 1 - x),
                            7 => (w - 1 - y, h - 1 - x),
                            8 => (w - 1 - y, x),
                            _ => (x, y),
                        };
                        assert_eq!(upright.pixels[y * upright.width + x], src.pixels[v * w + u]);
                    }
                }
            }
            assert_eq!(
                image::jpeg_samples(&bytes, None).unwrap(),
                image::jpeg_samples(COLOUR, None).unwrap()
            );
        }
    }
    for seg in [
        exif(0, false, 3, 1),
        exif(9, true, 3, 1),
        exif(6, false, 4, 1),
        exif(6, true, 3, 2),
    ] {
        assert_eq!(
            read(&tagged(&seg)).unwrap().pixels,
            read(COLOUR).unwrap().pixels
        );
    }
    let two = [exif(3, true, 3, 1), exif(6, false, 3, 1)].concat();
    assert_eq!(
        read(&tagged(&two)).unwrap().pixels,
        read(&tagged(&exif(3, true, 3, 1))).unwrap().pixels
    );
}

// Two one-bit Huffman codes, DC zero and AC end-of-block.
fn blank(w: u16, h: u16, progressive: bool) -> Vec<u8> {
    let mut file = vec![255, 216];
    let mut segment = |marker, body: &[u8]| {
        file.extend([255, marker]);
        file.extend(((body.len() + 2) as u16).to_be_bytes());
        file.extend(body);
    };
    let mut q = [1; 65];
    q[0] = 0;
    segment(0xdb, &q);
    let [a, b] = h.to_be_bytes();
    let [c, d] = w.to_be_bytes();
    segment(
        if progressive { 0xc2 } else { 0xc0 },
        &[8, a, b, c, d, 1, 1, 0x11, 0],
    );
    for ty in [0, 16] {
        let mut huff = [0; 18];
        huff[0] = ty;
        huff[1] = 1;
        segment(0xc4, &huff);
    }
    segment(0xda, &[1, 1, 0, 0, 63, 0]);
    let n = (w as usize).div_ceil(8) * (h as usize).div_ceil(8);
    file.resize(file.len() + n.div_ceil(4), 0);
    file.extend([255, 217]);
    file
}
#[test]
fn large_baselines_stream_at_a_safe_scale_and_progressive_images_remain_bounded() {
    let bytes = blank(6400, 6400, false);
    assert_eq!(jpeg_dimensions(&bytes), Some((6400, 6400)));
    assert!(jpeg_scaled(&bytes, 1, &|| false).is_err());
    let im = read(&bytes).unwrap();
    assert_eq!((im.width, im.height), (3200, 3200));
    assert_eq!(im.pixels[0], [128, 128, 128, 255]);
    assert_eq!(im.pixels.last(), im.pixels.first());
    drop(im);
    assert!(read(&blank(13_000, 13_000, false)).is_err());
    let wide = read(&blank(24000, 64, false)).unwrap();
    assert_eq!((wide.width, wide.height), (12000, 32));
    let progressive = blank(6400, 6400, true);
    for den in [1, 2, 4, 8] {
        assert!(jpeg_scaled(&progressive, den, &|| false).is_err());
    }
    for den in [0, 3, 16] {
        assert!(jpeg_scaled(COLOUR, den, &|| false).is_err());
    }
    assert_eq!(image::jpeg_preview_scale((6000, 4753), (300, 238)), 8);
    assert_eq!(image::jpeg_preview_scale((6000, 4753), (1350, 1069)), 4);
    assert_eq!(image::jpeg_preview_scale((41, 201), (52, 256)), 1);
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = AtomicUsize::new(0);
    let cancelled = jpeg_scaled(&bytes, 2, &|| calls.fetch_add(1, Ordering::Relaxed) >= 22);
    assert_eq!(cancelled.unwrap_err(), "Image decoding cancelled");
}

#[test]
fn scanline_writers_match_grayscale_rgb_and_rotated_progressive_samples() {
    let gray = &include_bytes!("fixtures/images/jpegGray8.jpg")[..];
    let progressive = &include_bytes!("fixtures/images/jpegProgressive.jpg")[..];
    for bytes in [gray, RGB, COLOUR, progressive, YCCK] {
        let raw = image::jpeg_samples(bytes, None).unwrap();
        let (w, h, n, ref samples) = raw;
        let full = read(bytes).unwrap();
        assert_eq!(samples.len(), w * h * n);
        if n == 1 || n == 3 {
            for (p, s) in full.pixels.iter().zip(samples.chunks_exact(n)) {
                let expected = if n == 1 {
                    [s[0]; 3]
                } else {
                    [s[0], s[1], s[2]]
                };
                assert_eq!(p[..3], expected);
                assert_eq!(p[3], 255);
            }
        }
        for turn in 2..=8 {
            let file = [&bytes[..2], &exif(turn, false, 3, 1), &bytes[2..]].concat();
            assert_eq!(image::jpeg_samples(&file, None).unwrap(), raw);
            for scale in [1, 2, 4, 8] {
                let src = jpeg_scaled(bytes, scale, &|| false).unwrap();
                let rotated = jpeg_scaled(&file, scale, &|| false).unwrap();
                let (w, h) = (src.width, src.height);
                let size = if turn >= 5 { (h, w) } else { (w, h) };
                assert_eq!((rotated.width, rotated.height), size);
                for y in 0..h {
                    for x in 0..w {
                        let dst = match turn {
                            2 => y * w + w - 1 - x,
                            3 => (h - 1 - y) * w + w - 1 - x,
                            4 => (h - 1 - y) * w + x,
                            5 => x * h + y,
                            6 => x * h + h - 1 - y,
                            7 => (w - 1 - x) * h + h - 1 - y,
                            8 => (w - 1 - x) * h + y,
                            _ => unreachable!(),
                        };
                        assert_eq!(
                            rotated.pixels[dst],
                            src.pixels[y * w + x],
                            "turn {turn}, scale {scale}, at {x},{y}"
                        );
                    }
                }
            }
        }
    }
}
