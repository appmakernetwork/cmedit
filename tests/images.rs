//! The small byte arrays come from test/Spec.hs. Keep the regressions usable
//! with an empty Cargo cache, without the Haskell tree or system decoders.
use cmedit_rs::formats::image::{read, recognized};

const LL: &[u8] = include_bytes!("fixtures/images/WebPLL.webp");
const LLA: &[u8] = include_bytes!("fixtures/images/WebPLLA.webp");
const VP8: &[u8] = include_bytes!("fixtures/images/WebPLossy.webp");
const VP8A: &[u8] = include_bytes!("fixtures/images/WebPLossyA.webp");

#[test]
fn webp_reference_pixels() {
    for data in [LL, LLA, VP8, VP8A] {
        assert!(recognized(data));
        assert_eq!(read(data).unwrap().kind, "WebP");
    }
    let p = read(LL).unwrap();
    assert_eq!((p.width, p.height), (2, 2));
    let mut expected = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 0, 255],
    ];
    assert_eq!(p.pixels, expected);
    for (p, alpha) in expected.iter_mut().zip([255, 128, 64, 0]) {
        p[3] = alpha
    }
    assert_eq!(read(LLA).unwrap().pixels, expected);
    let p = read(VP8).unwrap();
    assert_eq!((p.width, p.height), (8, 8));
    assert_eq!(
        [0, 7, 56, 63].map(|i| p.pixels[i]),
        [
            [198, 51, 33, 255],
            [18, 62, 197, 255],
            [200, 50, 33, 255],
            [19, 61, 197, 255]
        ]
    );
    let p = read(VP8A).unwrap();
    assert_eq!(p.pixels[0], [198, 51, 33, 255]);
    assert_eq!(p.pixels[7], [18, 62, 197, 40]);
}

fn chunk(name: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    let mut data = name.to_vec();
    data.extend((bytes.len() as u32).to_le_bytes());
    data.extend(bytes);
    if bytes.len() % 2 == 1 {
        data.push(0)
    }
    data
}
fn container(chunks: &[&[u8]]) -> Vec<u8> {
    let mut parts = b"WEBP".to_vec();
    for c in chunks {
        parts.extend_from_slice(c)
    }
    chunk(b"RIFF", &parts)
}
#[test]
fn webp_alpha_predictors_preserve_full_plane() {
    fn alpha(x: usize, y: usize) -> i32 {
        ((x * 37 + y * 91 + x * y * 13) % 256) as i32
    }
    for filter in 0..=3 {
        let mut raw = vec![filter << 2];
        let mut want = read(VP8).unwrap();
        for y in 0..8 {
            for x in 0..8 {
                let prev = if filter == 0 || x + y == 0 {
                    0
                } else if x == 0 {
                    alpha(x, y - 1)
                } else if y == 0 || filter == 1 {
                    alpha(x - 1, y)
                } else if filter == 2 {
                    alpha(x, y - 1)
                } else {
                    (alpha(x - 1, y) + alpha(x, y - 1) - alpha(x - 1, y - 1)).clamp(0, 255)
                };
                raw.push((alpha(x, y) - prev) as u8);
                want.pixels[y * 8 + x][3] = alpha(x, y) as u8;
            }
        }
        let b = container(&[
            &chunk(b"VP8X", &[16, 0, 0, 0, 7, 0, 0, 7, 0, 0]),
            &chunk(b"ALPH", &raw),
            &VP8[12..],
        ]);
        assert_eq!(read(&b).unwrap().pixels, want.pixels);
    }
}
#[test]
fn webp_first_frame_offset_and_chunk_limits() {
    let mut frame = vec![1, 0, 0, 2, 0, 0, 1, 0, 0, 1, 0, 0, 20, 0, 0, 0];
    frame.extend_from_slice(&LLA[12..]);
    let canvas = chunk(b"VP8X", &[18, 0, 0, 0, 9, 0, 0, 7, 0, 0]);
    let data = container(&[
        &canvas,
        &chunk(b"JUNK", &[1, 2, 3]),
        &chunk(b"ANMF", &frame),
        &chunk(b"ANMF", &frame),
    ]);
    let img = read(&data).unwrap();
    let mut want = vec![[0; 4]; 80];
    for (i, p) in read(LLA).unwrap().pixels.into_iter().enumerate() {
        want[42 + 10 * (i / 2) + i % 2] = p
    }
    assert_eq!((img.width, img.height), (10, 8));
    assert_eq!(img.pixels, want);
    let mut nested = vec![0; 16];
    nested.extend(chunk(b"ANMF", &frame));
    assert!(read(&container(&[&chunk(b"ANMF", &nested)])).is_err());
    assert!(read(&container(&[&chunk(b"VP8L", &[47, 255, 255, 255, 15])])).is_err());
    assert!(read(&container(&[b"VP8 \xff\xff\xff\xff"])).is_err());
    assert!(read(&container(&[&chunk(b"ALPH", &[3]), &VP8[12..]])).is_err());
    assert!(read(&container(&[&chunk(b"VP8L", &[47, 0, 0, 0, 0, 0b101101])])).is_err());
    assert!(!recognized(b"RIFF\x04\0\0\0WAVE"));
}
#[test]
fn webp_truncation_and_bit_flips_are_bounded() {
    for data in [LL, LLA, VP8, VP8A] {
        for i in 0..data.len() {
            assert!(read(&data[..i]).is_err());
            for mask in [1, 128] {
                let mut changed = data.to_vec();
                changed[i] ^= mask;
                if let Ok(img) = read(&changed) {
                    assert_eq!(img.pixels.len(), img.width * img.height)
                }
            }
        }
    }
}

const JXL_RGBA: &[u8] = include_bytes!("fixtures/images/JxlLossless.jxl");
const JXL_DCT: &[u8] = include_bytes!("fixtures/images/JxlLossy.jxl");

#[test]
fn jpeg_xl_reference_lossless_and_multipart() {
    let mut pixels = Vec::new();
    for y in 0..4 {
        for x in 0..4 {
            pixels.push([x * 60, y * 60, x * y * 17, 255 - (x + y) * 20])
        }
    }
    assert!(recognized(JXL_RGBA) && recognized(JXL_DCT));
    let img = read(JXL_RGBA).unwrap();
    assert_eq!((img.width, img.height, img.kind), (4, 4, "JPEG XL"));
    assert_eq!(img.pixels, pixels);
    let start = JXL_RGBA.windows(4).position(|p| p == b"jxlc").unwrap();
    let raw = &JXL_RGBA[start + 4..];
    assert_eq!(read(raw).unwrap().pixels, pixels);
    let mut split = JXL_RGBA[..start - 4].to_vec();
    for (seq, bytes) in [(0u32, &raw[..18]), (0x80000001, &raw[18..])] {
        split.extend_from_slice(&((bytes.len() + 12) as u32).to_be_bytes());
        split.extend_from_slice(b"jxlp");
        split.extend_from_slice(&seq.to_be_bytes());
        split.extend_from_slice(bytes);
        if seq == 0 {
            assert!(read(&split).is_err())
        }
    }
    assert_eq!(read(&split).unwrap().pixels, pixels);
    split[start + 7] = 4;
    assert!(read(&split).is_err());
}

#[test]
fn jpeg_xl_reversible_colour_two_preserves_blue() {
    // cjxl -d 0 -C 2 --modular_palette_colors=0 on this 11x9 RGB ramp.
    let data = include_bytes!("fixtures/images/rct2.jxl");
    let img = read(data).unwrap();
    assert_eq!((img.width, img.height), (11, 9));
    for y in 0..9 {
        for x in 0..11 {
            assert_eq!(
                img.pixels[y * 11 + x],
                [(x * 21) as u8, (y * 29) as u8, (x * 33 + y * 19) as u8, 255]
            )
        }
    }
}
#[test]
fn jpeg_xl_truncation_and_mutations_do_not_panic() {
    assert!(read(&JXL_DCT[..60]).is_err());
    for data in [
        JXL_RGBA,
        JXL_DCT,
        include_bytes!("fixtures/images/rct2.jxl"),
    ] {
        for i in 0..data.len() {
            let _ = read(&data[..i]);
            for mask in [1, 128] {
                let mut copy = data.to_vec();
                copy[i] ^= mask;
                if let Ok(image) = read(&copy) {
                    assert_eq!(image.width * image.height, image.pixels.len())
                }
            }
        }
    }
}

#[test]
fn jpeg_xl_reference_vardct() {
    let img = read(JXL_DCT).unwrap();
    assert_eq!((img.width, img.height), (16, 16));
    let samples = [(0, 0), (15, 0), (0, 15), (15, 15), (7, 9)].map(|(x, y)| img.pixels[y * 16 + x]);
    assert_eq!(
        samples,
        [
            [0, 7, 127, 255],
            [235, 11, 129, 255],
            [25, 237, 133, 255],
            [243, 239, 128, 255],
            [114, 142, 127, 255]
        ]
    );
}
