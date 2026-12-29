//! The BMP and Netpbm builders from ThumbSpec. Use the same pixel
//! functions, padding, palette, bit order and Netpbm maximum samples so
//! that even the offsets of the corruption tests match the originals.
fn smooth(w: usize, h: usize, x: usize, y: usize) -> [usize; 3] {
    [
        x * 255 / (w - 1),
        y * 255 / (h - 1),
        (x + y) * 255 / (w + h - 2),
    ]
}
fn split(x: usize) -> [usize; 3] {
    [if x < 75 { 0 } else { 255 }; 3]
}
fn bits(row: &[bool]) -> Vec<u8> {
    row.chunks(8)
        .map(|part| {
            part.iter()
                .enumerate()
                .fold(0, |acc, (i, &bit)| acc | (u8::from(bit) << (7 - i)))
        })
        .collect()
}
pub(super) fn bmp(depth: usize, down: bool, w: usize, h: usize) -> Vec<u8> {
    bmp_gradient(depth, down, w, h, (w, h))
}
pub(super) fn bmp_gradient(
    depth: usize,
    down: bool,
    w: usize,
    h: usize,
    gradient: (usize, usize),
) -> Vec<u8> {
    let count = if depth <= 8 { 1usize << depth } else { 0 };
    let stride = (w * depth).div_ceil(32) * 4;
    let start = 54 + 4 * count;
    let mut out = b"BM".to_vec();
    for field in [
        start + h * stride,
        0,
        start,
        40,
        w,
        if down { (-(h as i32)) as usize } else { h },
    ] {
        out.extend((field as u32).to_le_bytes());
    }
    out.extend([1, 0, depth as u8, 0]);
    for field in [0, stride * h, 2835, 2835, count, 0] {
        out.extend((field as u32).to_le_bytes());
    }
    for i in 0..count {
        let v = if depth == 1 { i * 255 } else { i } as u8;
        out.extend([v, v, v, 0]);
    }
    for j in 0..h {
        let y = if down { j } else { h - j - 1 };
        if depth == 1 {
            out.extend(bits(
                &(0..w).map(|x| split(x)[0] >= 128).collect::<Vec<_>>(),
            ));
        } else {
            for x in 0..w {
                let [r, g, b] = smooth(gradient.0, gradient.1, x, y);
                if depth == 24 {
                    out.extend([b as u8, g as u8, r as u8])
                } else {
                    out.push(((r + g + b) / 3) as u8)
                }
            }
        }
        out.resize(start + stride * (j + 1), 0);
    }
    out
}
pub(super) fn pnm(kind: u8, w: usize, h: usize, max: usize) -> Vec<u8> {
    build_pnm(kind, w, h, max, |x, y| smooth(w, h, x, y))
}
pub(super) fn split_pbm(w: usize, h: usize) -> Vec<u8> {
    build_pnm(4, w, h, 1, |x, _| split(x))
}
fn build_pnm(
    kind: u8,
    w: usize,
    h: usize,
    max: usize,
    f: impl Fn(usize, usize) -> [usize; 3],
) -> Vec<u8> {
    if kind == 3 {
        let mut body = Vec::new();
        for y in 0..h {
            for x in 0..w {
                body.extend(f(x, y).map(|n| n.to_string()));
            }
        }
        return format!("P3\n{w} {h}\n255\n{}", body.join(" ")).into_bytes();
    }
    let mut out = format!("P{kind}\n# a comment\n{w} {h}\n").into_bytes();
    if kind != 4 {
        out.extend(format!("{max}\n").as_bytes());
    }
    for y in 0..h {
        let mut row = Vec::new();
        for x in 0..w {
            let rgb = f(x, y);
            let gray = rgb.iter().sum::<usize>() / 3;
            let mut sample = |v: usize| {
                let n = (v * max / 255) as u16;
                if max > 255 {
                    out.extend(n.to_be_bytes())
                } else {
                    out.push(n as u8)
                }
            };
            match kind {
                6 => rgb.into_iter().for_each(sample),
                5 => sample(gray),
                4 => row.push(gray < 128),
                _ => unreachable!(),
            }
        }
        out.extend(bits(&row));
    }
    out
}
