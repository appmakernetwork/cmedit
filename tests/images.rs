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
