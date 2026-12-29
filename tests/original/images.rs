use super::Checks;
use crate::formats::{
    image::{self, Image, read, recognized},
    inflate,
};

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../fixtures/images/", $name))
    };
}
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];
const LL: &[u8] = fixture!("WebPLL.webp");
const VP8: &[u8] = fixture!("WebPLossy.webp");
const GIF: &[u8] = fixture!("anim.gif");

pub(super) fn fingerprint(im: &Image) -> u64 {
    im.pixels
        .as_flattened()
        .iter()
        .fold(14695981039346656037u64, |hash, b| {
            (hash ^ *b as u64).wrapping_mul(1099511628211)
        })
}
fn size(im: &Image) -> (usize, usize) {
    (im.width, im.height)
}
pub(super) fn run(t: &mut Checks) {
    let pics: [&[u8]; 4] = [
        fixture!("rgb.bmp"),
        fixture!("rgb.ppm"),
        fixture!("rgb.png"),
        LL,
    ];
    for (i, bytes) in pics.into_iter().enumerate() {
        t.ok([312, 313, 314, 317][i], recognized(bytes));
        let im = image::read_for_view(bytes, &|| false).map(|v| v.image);
        let id = 319 + 5 * i;
        t.eq(id, im.as_ref().map(size), Ok((2, 2)));
        for (j, p) in [RED, GREEN, BLUE, YELLOW].into_iter().enumerate() {
            t.eq(id + 1 + j, im.as_ref().map(|img| img.pixels[j]), Ok(p))
        }
    }
    // Rust's header-only test is a predicate. Suffixes here are deliberately incomplete.
    t.ok(315, recognized(b"\xff\xd8\xff\xe0"));
    t.ok(316, recognized(b"GIF89a..."));
    t.ok(318, !recognized(b"hello, world"));
    let im = read(fixture!("WebPLLA.webp")).unwrap();
    for (i, p) in [RED, [0, 255, 0, 128], [0, 0, 255, 64], [255, 255, 0, 0]]
        .into_iter()
        .enumerate()
    {
        t.eq(339 + i, im.pixels[i], p);
    }
    let im = read(VP8).unwrap();
    t.eq(343, size(&im), (8, 8));
    for (i, (n, p)) in [
        (0, [198, 51, 33, 255]),
        (7, [18, 62, 197, 255]),
        (56, [200, 50, 33, 255]),
        (63, [19, 61, 197, 255]),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(344 + i, im.pixels[n], p)
    }
    let a = read(fixture!("WebPLossyA.webp")).unwrap();
    t.eq(348, a.pixels[0], [198, 51, 33, 255]);
    t.eq(349, a.pixels[7], [18, 62, 197, 40]);
    t.ok(350, read(&VP8[..30]).is_err());
    jxl(t);
    for (i, bytes) in [
        fixture!("alpha1.webp"),
        fixture!("alpha2.webp"),
        fixture!("alpha3.webp"),
    ]
    .iter()
    .enumerate()
    {
        let img = read(*bytes).unwrap();
        let alpha = (0..8)
            .flat_map(|y| (0..8).map(move |x| ((x * 37 + y * 91 + x * y * 13) % 256) as u8))
            .collect::<Vec<_>>();
        t.eq(
            374 + i,
            img.pixels.iter().map(|p| p[3]).collect::<Vec<_>>(),
            alpha,
        )
    }
    let cyclic = &[
        71, 73, 70, 56, 57, 97, 4, 0, 2, 0, 0x81, 0, 0, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255,
        0x2c, 0, 0, 0, 0, 4, 0, 2, 0, 0, 2, 3, 0xc4, 0x7d, 5, 0, 0x3b,
    ];
    t.eq(
        377,
        read(cyclic).map(|img| img.pixels),
        Ok(vec![[0, 0, 0, 255]; 8]),
    );
    png(t);
    gif(t)
}
fn jxl(t: &mut Checks) {
    let lossless = fixture!("JxlLossless.jxl").as_slice();
    let lossy = fixture!("JxlLossy.jxl").as_slice();
    t.ok(351, recognized(lossless));
    t.ok(352, recognized(lossy));
    let im = read(lossless).unwrap();
    t.eq(353, size(&im), (4, 4));
    t.eq(
        354,
        im.pixels,
        (0..4)
            .flat_map(|y| (0..4).map(move |x| [x * 60, y * 60, x * y * 17, 255 - (x + y) * 20]))
            .collect::<Vec<_>>(),
    );
    let im = read(lossy).unwrap();
    t.eq(355, size(&im), (16, 16));
    t.eq(
        356,
        [(0, 0), (15, 0), (0, 15), (15, 15), (7, 9)].map(|(x, y)| im.pixels[y * 16 + x]),
        [
            [0, 7, 127, 255],
            [235, 11, 129, 255],
            [25, 237, 133, 255],
            [243, 239, 128, 255],
            [114, 142, 127, 255],
        ],
    );
    t.ok(357, read(&lossy[..60]).is_err());
    t.ok(
        358,
        std::panic::catch_unwind(|| {
            let force = |b: &[u8]| {
                if let Ok(im) = read(b) {
                    std::hint::black_box(
                        im.pixels
                            .as_flattened()
                            .iter()
                            .map(|&p| u64::from(p))
                            .sum::<u64>(),
                    );
                }
            };
            for src in [lossless, lossy] {
                for i in 0..src.len() {
                    force(&src[..i]);
                    for mask in [1, 128] {
                        let mut b = src.to_vec();
                        b[i] ^= mask;
                        force(&b);
                    }
                }
            }
        })
        .is_ok(),
    );
}
fn gif(t: &mut Checks) {
    let frames = |b: &[u8]| image::read_frames_with(b, &|| false);
    let all = frames(GIF).unwrap();
    t.eq(496, all.len(), 3);
    t.eq(
        497,
        all.iter().map(|f| f.1).collect::<Vec<_>>(),
        [500, 100, 300],
    );
    for (i, (frame, idx, p)) in [
        (0, 0, RED),
        (0, 1, GREEN),
        (0, 2, BLUE),
        (0, 3, YELLOW),
        (1, 0, YELLOW),
        (1, 1, GREEN),
        (1, 2, BLUE),
        (2, 0, [0; 4]),
        (2, 1, [0; 4]),
        (2, 2, BLUE),
        (2, 3, YELLOW),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(498 + i, all.get(frame).map(|f| f.0.pixels[idx]), Some(p))
    }
    t.eq(509, read(GIF).unwrap().pixels[0], RED);
    t.eq(
        510,
        image::gif_frames(GIF, 2, &|| false).map(|v| v.len()),
        Ok(2),
    );
    t.eq(511, frames(&GIF[..25 + 25 + 4]).map(|v| v.len()), Ok(1));
    t.ok(512, frames(b"GIF89a\x30\x75\x30\x75\x91\0\0").is_err());
}
#[rustfmt::skip]
const PNG:&[(&[u8],u64)]=&[
    (fixture!("ct0-bd1-adam1.png").as_slice(),0xf7a083887a2ea138),
    (fixture!("ct0-bd2-adam1.png").as_slice(),0xd95151e052512bc8),
    (fixture!("ct0-bd4-adam1.png").as_slice(),0x8694652812e3e538),
    (fixture!("ct0-bd8-adam1.png").as_slice(),0x5531be675f6c50ed),
    (fixture!("ct0-bd16-adam1.png").as_slice(),0xd7338c8e89212fc5),
    (fixture!("ct2-bd8-adam1.png").as_slice(),0x0032259d97444762),
    (fixture!("ct2-bd16-adam1.png").as_slice(),0x90db9da44ec3c158),
    (fixture!("ct3-bd1-adam1.png").as_slice(),0x0a5baece841287e0),
    (fixture!("ct3-bd2-adam1.png").as_slice(),0x5f8e8f99f9702160),
    (fixture!("ct3-bd4-adam1.png").as_slice(),0x2baedc1cd96b0db0),
    (fixture!("ct3-bd8-adam1.png").as_slice(),0x2baedc1cd96b0db0),
    (fixture!("ct4-bd8-adam1.png").as_slice(),0x2826832d6afd67c0),
    (fixture!("ct4-bd16-adam1.png").as_slice(),0x5719dc19eee28986),
    (fixture!("ct6-bd8-adam0.png").as_slice(),0x1eb16f4dafa27935),
    (fixture!("ct6-bd8-adam1.png").as_slice(),0x1eb16f4dafa27935),
    (fixture!("ct6-bd16-adam1.png").as_slice(),0xee7a6bb9677b5db4),
];
fn png(t: &mut Checks) {
    let bad=b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x02\x08\x02\0\0\0\0\0\0\0\0\0\0\x04IDAT\xde\xad\xbe\xef\0\0\0\0\0\0\0\0IEND\0\0\0\0";
    t.ok(380, read(bad).is_err());
    for (i, &(data, expected)) in PNG.iter().enumerate() {
        let img = read(data).unwrap();
        t.eq(381 + 2 * i, size(&img), (9, 9));
        t.eq(382 + 2 * i, fingerprint(&img), expected)
    }
    let (data, expected) = PNG[0];
    let mut out = data[..8].to_vec();
    let mut data = &data[8..];
    while !data.is_empty() {
        let n = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
        if &data[4..8] == b"IDAT" {
            for &b in &data[8..8 + n] {
                out.extend(1u32.to_be_bytes());
                let start = out.len();
                out.extend(b"IDAT");
                out.push(b);
                out.extend(inflate::crc32(&out[start..]).to_be_bytes());
            }
        } else {
            out.extend(&data[..12 + n])
        }
        data = &data[12 + n..]
    }
    t.eq(495, read(&out).as_ref().map(fingerprint), Ok(expected));
}
