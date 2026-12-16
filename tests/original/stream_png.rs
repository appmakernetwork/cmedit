//! Spec.hs 1504–1555. The original fixtures deliberately leave checksums
//! zero. Keep those bytes (including the insertion at byte 300) and also
//! use checked controls so a common CRC error cannot mask a pixel bug.
use super::png;
use crate::{
    formats::{
        image::{self, Image},
        inflate::crc32,
    },
    original::{Checks, Scratch},
};
use std::fs::File;

const W: usize = 37;
const H: usize = 23;
fn fixtures(checked: bool) -> [Vec<u8>; 5] {
    let chunk = |tag: &[u8; 4], data: &[u8]| {
        let mut b = Vec::from((data.len() as u32).to_be_bytes());
        b.extend(tag);
        b.extend(data);
        let crc = if checked { crc32(&b[4..]) } else { 0 };
        b.extend(crc.to_be_bytes());
        b
    };
    let head = |colour| {
        chunk(
            b"IHDR",
            &[0, 0, 0, W as u8, 0, 0, 0, H as u8, 8, colour, 0, 0, 0],
        )
    };
    let deflate = |indexed| {
        let mut scan = vec![];
        for y in 0..H {
            scan.push(0);
            for x in 0..W {
                if indexed {
                    scan.push(x as u8)
                } else {
                    scan.extend([(7 * x) as u8, (11 * y) as u8, (x * y) as u8])
                }
            }
        }
        let n = scan.len() as u16;
        let mut b = vec![0x78, 0x01, 1];
        b.extend(n.to_le_bytes());
        b.extend((!n).to_le_bytes());
        let (mut lo, mut hi) = (1u32, 0u32);
        for v in scan {
            b.push(v);
            lo = (lo + v as u32) % 65521;
            hi = (hi + lo) % 65521;
        }
        b.extend(if checked {
            (hi << 16 | lo).to_be_bytes()
        } else {
            [0; 4]
        });
        b
    };
    let sig = image::png::MAGIC;
    let palette = chunk(
        b"PLTE",
        &(0..256)
            .flat_map(|i| [(i * 5) as u8, 200, (255 - i) as u8])
            .collect::<Vec<_>>(),
    );
    let idats = deflate(true)
        .chunks(50)
        .flat_map(|c| chunk(b"IDAT", c))
        .collect::<Vec<_>>();
    let end = chunk(b"IEND", &[]);
    let pal = head(3);
    let rgb = [sig, &head(2), &chunk(b"IDAT", &deflate(false)), &end].concat();
    let at = if checked { 5 * 62 } else { 300 };
    let mixed = [
        sig,
        &pal,
        &palette,
        &idats[..at],
        &chunk(b"tEXt", b"A\0B"),
        &idats[at..],
        &end,
    ]
    .concat();
    let short = mixed[..mixed.len() - 400].to_vec();
    let late_palette = [sig, &pal, &idats, &palette, &end].concat();
    let late_header = [sig, &palette, &idats, &pal, &end].concat();
    [rgb, mixed, short, late_palette, late_header]
}
fn pixels(im: Image) -> (usize, usize, Vec<[u8; 4]>) {
    (im.width, im.height, im.pixels)
}
pub(crate) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    let stream = |b: &[u8]| {
        let file = File::open(tmp.file("stream.png", b)).unwrap();
        png::try_stream(&b[..8], b.len() as u64, 0, file, &|| false)
            .map(|r| r.map(|v| pixels(v.image)))
    };
    let original = fixtures(false);
    let good = fixtures(true);
    for (i, b) in original[..3].iter().enumerate() {
        t.eq(
            485 + i,
            stream(b),
            Some(image::read_for_view(b, &|| false).map(|v| pixels(v.image))),
        );
        let control = stream(&good[i]).unwrap();
        if i < 2 {
            let (w, h, data) = control.unwrap();
            assert_eq!((w, h, data.len()), (W, H, W * H));
            assert_eq!(image::read(&good[i]).unwrap().pixels, data);
            for (k, p) in data.iter().enumerate() {
                let (x, y) = (k % W, k / W);
                assert_eq!(
                    *p,
                    if i == 0 {
                        [(7 * x) as u8, (11 * y) as u8, (x * y) as u8, 255]
                    } else {
                        [(x * 5) as u8, 200, (255 - x) as u8, 255]
                    }
                );
            }
        } else {
            assert!(control.is_err() && image::read(&good[i]).is_err());
        }
    }
    // Check both wire forms. In the checked version the parser reaches
    // the structural error without first stopping at the checksum.
    let fallback = |i: usize| {
        [
            stream(&original[i]).map(|r| r.map(|_| ())),
            stream(&good[i]).map(|r| r.map(|_| ())),
        ]
    };
    t.eq(488, fallback(3), [None, None]);
    t.ok(489, image::read_for_view(&original[3], &|| false).is_ok());
    t.eq(490, fallback(4), [None, None]);
}
