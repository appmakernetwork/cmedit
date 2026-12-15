//! ImageEncodeSpec. Preserve the original pixel generators, coding
//! parameters, colour-type checks, error tolerances and marker assertions.
use super::{Checks, image_view::blank};
use crate::formats::{
    image::{
        self,
        Encoding::{Jpeg, Png},
        Image,
    },
    inflate::crc32,
};
pub(crate) fn make(w: usize, h: usize, mut f: impl FnMut(usize, usize) -> [u8; 4]) -> Image {
    let mut img = blank(w, h, "RGBA");
    for (i, p) in img.pixels.iter_mut().enumerate() {
        *p = f(i % w, i / w);
    }
    img
}
pub(crate) fn solid(w: usize, h: usize, p: [u8; 4]) -> Image {
    make(w, h, |_, _| p)
}
fn gradient(w: usize, h: usize) -> Image {
    make(w, h, |x, y| {
        [
            (x * 255 / (w - 1).max(1)) as u8,
            (y * 255 / (h - 1).max(1)) as u8,
            ((x + y) * 255 / (w + h - 2).max(1)) as u8,
            255,
        ]
    })
}
fn noise(w: usize, h: usize, seed: u32) -> Image {
    seeded(w, h, seed, false)
}
pub(crate) fn seeded(w: usize, h: usize, mut seed: u32, alpha: bool) -> Image {
    make(w, h, |_, _| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        [
            seed as u8,
            (seed >> 8) as u8,
            (seed >> 16) as u8,
            if alpha { (seed >> 24) as u8 } else { 255 },
        ]
    })
}
pub(crate) fn png(img: &Image) -> Vec<u8> {
    let mut b = Vec::new();
    Png.write(img, &mut b, || false).unwrap();
    b
}
fn jpeg(img: &Image, q: i32) -> Vec<u8> {
    let mut b = Vec::new();
    if q == 90 {
        Jpeg.write(img, &mut b, || false).unwrap()
    } else {
        image::write_quality(img, &mut b, || false, q).unwrap()
    }
    b
}
pub(crate) fn dims(img: &Image) -> (usize, usize) {
    (img.width, img.height)
}
fn err<'a>(a: &'a Image, b: &'a Image) -> impl Iterator<Item = u8> + 'a {
    a.pixels
        .iter()
        .zip(&b.pixels)
        .flat_map(|(x, y)| (0..3).map(move |k| x[k].abs_diff(y[k])))
}
fn mae(a: &Image, b: &Image) -> f64 {
    if dims(a) != dims(b) {
        return f64::INFINITY;
    }
    err(a, b).map(f64::from).sum::<f64>() / (3 * a.pixels.len()) as f64
}
fn close(a: &Image, encoded: &[u8], tol: u8) -> bool {
    image::read(encoded).is_ok_and(|b| dims(a) == dims(&b) && err(a, &b).all(|d| d <= tol))
}
pub(super) fn run(t: &mut Checks) {
    for (i, (bytes, want)) in [
        (b"".as_slice(), 0),
        (b"123456789", 0xcbf43926),
        (b"IEND", 0xae426082),
        (&[0], 0xd202ef8d),
        (&[255], 0xff000000),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(5470 + i, crc32(bytes), want);
    }
    t.eq(5475, image::DEFAULT_QUALITY, 90);
    // Dimensions are unsigned and buffers are made of whole RGBA pixels.
    // Exercise the corresponding out-of-range values and one pixel short/long.
    for (id, enc) in [(5476, Png), (5483, Jpeg)] {
        for (i, (w, h, len)) in [
            (0, 4, 0),
            (4, 0, 0),
            ((-1isize) as usize, 4, 0),
            (4, (-2isize) as usize, 0),
            (1, 1, 0),
            (1, 1, 2),
        ]
        .into_iter()
        .enumerate()
        {
            let mut im = solid(len, 1, [1, 2, 3, 4]);
            im.width = w;
            im.height = h;
            t.ok(id + i, enc.write(&im, &mut vec![], || false).is_err());
        }
    }
    let mut one = solid(1, 1, [10, 20, 30, 255]);
    one.width = 2;
    one.height = 2;
    t.ok(5482, Png.write(&one, &mut vec![], || false).is_err());
    for (id, w, h) in [(5489, 65536, 1), (5490, 1, 65536)] {
        t.ok(
            id,
            Jpeg.write(&solid(w, h, [128; 4]), &mut vec![], || false)
                .is_err(),
        )
    }
    for (i, (img, ct)) in [
        (solid(1, 1, [12, 34, 56, 255]), 2),
        (solid(1, 1, [12, 34, 56, 128]), 6),
        (
            make(16, 12, |x, y| {
                [(x * 16) as u8, (y * 20) as u8, ((x ^ y) * 15) as u8, 255]
            }),
            2,
        ),
        (
            make(20, 15, |x, y| {
                [
                    (x * 13) as u8,
                    (y * 17) as u8,
                    ((x + y) * 7) as u8,
                    (x * 13 + y * 5) as u8,
                ]
            }),
            6,
        ),
        (
            make(8, 8, |x, y| {
                [100, 150, 200, if x == 7 && y == 7 { 254 } else { 255 }]
            }),
            6,
        ),
        (gradient(17, 5), 2),
        (
            make(5, 17, |x, y| {
                [(x * 50) as u8, (y * 14) as u8, 99, (y * 15) as u8]
            }),
            6,
        ),
        (gradient(1, 19), 2),
        (gradient(19, 1), 2),
        (gradient(64, 64), 2),
        (noise(32, 32, 0x12345678), 2),
    ]
    .into_iter()
    .enumerate()
    {
        let b = png(&img);
        let exact =
            image::read(&b).is_ok_and(|got| dims(&got) == dims(&img) && got.pixels == img.pixels);
        t.eq(5491 + i, (b.get(25).copied(), exact), (Some(ct), true));
    }
    let b = png(&gradient(17, 5));
    t.ok(5502, b == png(&gradient(17, 5)));
    t.ok(5503, b.starts_with(b"\x89PNG\r\n\x1a\n"));
    t.ok(5504, b.ends_with(b"\0\0\0\0IEND\xae\x42\x60\x82"));
    let g = gradient(64, 64);
    let b = jpeg(&g, 90);
    t.ok(5505, b.starts_with(b"\xff\xd8\xff\xe0\0\x10JFIF\0"));
    t.ok(5506, b.ends_with(b"\xff\xd9"));
    let sof = b.windows(19).find(|s| s.starts_with(b"\xff\xc0\0\x11\x08"));
    t.eq(
        5507,
        sof.map(|s| [s[9], s[11], s[14], s[17]]),
        Some([3, 17, 17, 17]),
    );
    let img = image::read(&b).ok();
    t.eq(5508, img.as_ref().map(dims), Some((64, 64)));
    t.ok(5509, img.is_some_and(|x| mae(&g, &x) < 3.));
    for (i, [r, g, b]) in [
        [255; 3],
        [0; 3],
        [128; 3],
        [220, 30, 25],
        [25, 210, 40],
        [30, 50, 230],
    ]
    .into_iter()
    .enumerate()
    {
        let src = solid(16, 16, [r, g, b, 255]);
        t.ok(5510 + i, close(&src, &jpeg(&src, 90), 2))
    }
    for (i, (w, h)) in [(1, 1), (17, 5), (5, 17), (9, 9)].into_iter().enumerate() {
        let src = solid(w, h, [240, 240, 240, 255]);
        t.ok(5516 + i, close(&src, &jpeg(&src, 90), 2))
    }
    let line = make(16, 16, |x, _| {
        if x == 8 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 255, 255]
        }
    });
    t.ok(
        5520,
        image::read(&jpeg(&line, 95)).is_ok_and(|im| {
            let p = im.pixels[8 * 16 + 8];
            p[0] > 220 && p[2] < 35
        }),
    );
    let q = gradient(24, 24);
    t.ok(
        5521,
        [0, -50].into_iter().all(|n| jpeg(&q, n) == jpeg(&q, 1)),
    );
    t.ok(
        5522,
        [101, 999].into_iter().all(|n| jpeg(&q, n) == jpeg(&q, 100)),
    );
    let tex = noise(32, 32, 0xcafebabe);
    let lo = jpeg(&tex, 20);
    let hi = jpeg(&tex, 95);
    t.ok(5523, hi.len() > lo.len());
    t.ok(
        5524,
        match (image::read(&hi), image::read(&lo)) {
            (Ok(h), Ok(l)) => mae(&tex, &h) < mae(&tex, &l),
            _ => false,
        },
    );
    for (id, src, want, tol) in [
        (5525, [0; 4], [255; 4], 2),
        (5526, [0, 0, 0, 128], [127, 127, 127, 255], 2),
        (5527, [255, 0, 0, 128], [255, 127, 127, 255], 3),
    ] {
        t.ok(
            id,
            close(&solid(16, 16, want), &jpeg(&solid(16, 16, src), 90), tol),
        )
    }
    let n = noise(64, 64, 0xdeadbeef);
    let b = jpeg(&n, 98);
    t.ok(
        5528,
        b.windows(2).any(|s| s == [255, 0]) && image::read(&b).is_ok_and(|x| mae(&n, &x) < 4.),
    );
    let checker = make(16, 16, |x, y| {
        if (x / 8 + y / 8) % 2 == 0 {
            [0, 0, 0, 255]
        } else {
            [255; 4]
        }
    });
    t.ok(5529, close(&checker, &jpeg(&checker, 100), 3));
    t.ok(
        5530,
        image::read(&jpeg(&checker, 1)).is_ok_and(|x| dims(&x) == (16, 16)),
    );
    t.ok(5531, jpeg(&tex, 85) == jpeg(&tex, 85));
}
