//! Six vertical pixels per data byte. The same iterator drives the size
//! and overdraw check and the paint pass, with no list of expanded runs.
use super::{PIXELS, Picture, Place, Region, Vt};
use crate::dialog::Rect;

const LIMIT: usize = 10_000;
const VT340: [[usize; 3]; 16] = [
    [0, 0, 0],
    [20, 20, 80],
    [80, 13, 13],
    [20, 80, 20],
    [80, 20, 80],
    [20, 80, 80],
    [80, 80, 20],
    [53, 53, 53],
    [26, 26, 26],
    [33, 33, 60],
    [60, 26, 26],
    [33, 60, 33],
    [60, 33, 60],
    [33, 60, 60],
    [60, 60, 33],
    [80, 80, 80],
];

fn rgb(values: [usize; 3]) -> [u8; 4] {
    let [r, g, b] = values.map(|v| ((v.min(100) * 255 + 50) / 100) as u8);
    [r, g, b, 255]
}

fn hls([h, l, s]: [usize; 3]) -> [u8; 4] {
    // The DEC hue wheel starts at blue.
    let h = ((h.min(360) + 240) % 360) as f64 / 360.;
    let l = l.min(100) as f64 / 100.;
    let s = s.min(100) as f64 / 100.;
    let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
    let p = 2. * l - q;
    let byte = |x: f64| (255. * x.clamp(0., 1.)).round_ties_even() as u8;
    let channel = |x: f64| {
        if s == 0. {
            return byte(l);
        }
        let t = if x < 0. {
            x + 1.
        } else if x > 1. {
            x - 1.
        } else {
            x
        };
        byte(if t < 1. / 6. {
            p + (q - p) * 6. * t
        } else if t < 0.5 {
            q
        } else if t < 2. / 3. {
            p + (q - p) * (2. / 3. - t) * 6.
        } else {
            p
        })
    };
    [channel(h + 1. / 3.), channel(h), channel(h - 1. / 3.), 255]
}

#[derive(Clone, Copy)]
struct Stream<'a>(&'a [u8]);
enum Op {
    Run(usize, u8),
    Home,
    Band,
    Color([usize; 5], usize),
    Size([usize; 4], usize),
}
impl Stream<'_> {
    fn number(&mut self) -> usize {
        let mut value = 0usize;
        while let Some((&b @ b'0'..=b'9', rest)) = self.0.split_first() {
            value = value
                .saturating_mul(10)
                .saturating_add((b - b'0') as usize)
                .min(1_000_000_000);
            self.0 = rest;
        }
        value
    }
    fn params<const N: usize>(&mut self) -> ([usize; N], usize) {
        let mut values = [0; N];
        let mut n = 0;
        loop {
            let value = self.number();
            if n < N {
                values[n] = value;
                n += 1;
            }
            let Some(rest) = self.0.strip_prefix(b";") else {
                break;
            };
            self.0 = rest;
        }
        (values, n)
    }
}
impl Iterator for Stream<'_> {
    type Item = Op;
    fn next(&mut self) -> Option<Op> {
        loop {
            let (&b, rest) = self.0.split_first()?;
            self.0 = rest;
            return Some(match b {
                b'?'..=b'~' => Op::Run(1, b - b'?'),
                b'!' => {
                    let n = self.number().max(1);
                    let Some((&c @ b'?'..=b'~', rest)) = self.0.split_first() else {
                        continue;
                    };
                    self.0 = rest;
                    Op::Run(n, c - b'?')
                }
                b'$' => Op::Home,
                b'-' => Op::Band,
                b'#' => {
                    let (v, n) = self.params();
                    Op::Color(v, n)
                }
                b'"' => {
                    let (v, n) = self.params();
                    Op::Size(v, n)
                }
                _ => continue,
            });
        }
    }
}

fn extent(bytes: &[u8], cap: usize) -> Option<(usize, usize)> {
    let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
    let (mut dw, mut dh) = (0, 0);
    let mut work = 0u64;
    for op in Stream(bytes) {
        match op {
            Op::Run(n, b) => {
                x += n;
                if x > LIMIT {
                    return None;
                }
                w = w.max(x);
                if b != 0 {
                    h = h.max(y + 8 - b.leading_zeros() as usize);
                    if h > LIMIT {
                        return None;
                    }
                    work += n as u64 * u64::from(b.count_ones());
                }
            }
            Op::Home => x = 0,
            Op::Band => {
                x = 0;
                y += 6;
            }
            Op::Size([_, _, a, b], n) => {
                if n >= 3 {
                    dw = a;
                }
                if n >= 4 {
                    dh = b;
                }
            }
            Op::Color(..) => {}
        }
    }
    w = w.max(dw);
    h = h.max(dh);
    (w > 0
        && h > 0
        && w <= LIMIT
        && h <= LIMIT
        && w * h <= cap
        && work <= 16 * (w * h) as u64 + 1_048_576)
        .then_some((w, h))
}

pub(crate) fn decode(bytes: &[u8], bg: [u8; 4], cap: usize) -> Option<Picture> {
    let (w, h) = extent(bytes, cap)?;
    let mut pixels = vec![bg; w * h];
    let mut palette = [[0u8, 0, 0, 255]; 1024];
    palette[..16].copy_from_slice(&VT340.map(rgb));
    let mut color = palette[0];
    let (mut x, mut y) = (0usize, 0usize);
    for op in Stream(bytes) {
        match op {
            Op::Run(n, mut bits) => {
                while bits != 0 {
                    let row = y + bits.trailing_zeros() as usize;
                    let start = row * w + x;
                    pixels.get_mut(start..start + n)?.fill(color);
                    bits &= bits - 1;
                }
                x += n;
            }
            Op::Home => x = 0,
            Op::Band => {
                x = 0;
                y += 6;
            }
            Op::Color([index, mode, a, b, c], n) => {
                let entry = &mut palette[index % 1024];
                if n == 5 {
                    match mode {
                        1 => *entry = hls([a, b, c]),
                        2 => *entry = rgb([a, b, c]),
                        _ => {}
                    }
                }
                color = *entry;
            }
            Op::Size(..) => {}
        }
    }
    Some(Picture::new(w, h, pixels.into_flattened()))
}

impl Vt {
    pub(in crate::vt) fn sixel(&mut self, bytes: &[u8]) {
        let Some(cell) = self.graphics_cell() else {
            return;
        };
        let end = bytes
            .iter()
            .position(|b| !b.is_ascii_digit() && *b != b';')
            .unwrap_or(bytes.len());
        let Some(data) = bytes[end..].strip_prefix(b"q") else {
            return;
        };
        let (params, _) = Stream(&bytes[..end]).params::<2>();
        let [_, r, g, b] = self.background.to_be_bytes();
        let bg = if params[1] == 1 {
            [0; 4]
        } else {
            [r, g, b, 255]
        };
        let Some(image) = decode(data, bg, PIXELS) else {
            return;
        };
        let Some(region) = Region::new(&image, Rect::default(), (0, 0), (0, 0), cell) else {
            return;
        };
        let key = self.pictures.insert(image, 0, 0);
        let (y, x) = if self.modes.sixel_display {
            (0, 0)
        } else {
            (self.grid.cursor.y, self.grid.cursor.x)
        };
        let at = self.anchor().plus(y);
        self.pictures.add(Place::new(key, at, x, region, true));
        if !self.modes.sixel_display {
            self.advance_picture(region, self.modes.sixel_right);
        }
    }
}
