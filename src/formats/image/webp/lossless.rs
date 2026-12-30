//! VP8L, including the headerless stream in compressed ALPH chunks.
use super::super::prefix::distance;
use super::super::{
    Image, Pixel, Result,
    prefix::{Bits, Prefix},
};

const ORDER: [usize; 19] = [
    17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
];

fn code(input: &mut Bits<'_>, size: usize) -> Result<Prefix> {
    if input.flag()? {
        let two = input.flag()?;
        let n = if input.flag()? { 8 } else { 1 };
        let first = input.get(n)?;
        if first >= size {
            return Err("Bad VP8L symbol");
        }
        if !two {
            return Ok(Prefix::single(first));
        }
        let second = input.get(8)?;
        if second >= size || first == second {
            return Err("Bad VP8L alphabet");
        }
        let mut lens = [0; 256];
        lens[first] = 1;
        lens[second] = 1;
        return Prefix::build(&lens);
    }
    let mut lengths = [0; 19];
    for &idx in &ORDER[..input.get(4)? + 4] {
        lengths[idx] = input.get(3)? as u8;
    }
    let tree = Prefix::build(&lengths)?;
    let max = if input.flag()? {
        let n = 2 + 2 * input.get(3)?;
        input.get(n)? + 2
    } else {
        size
    };
    if max > size {
        return Err("Oversized VP8L alphabet");
    }
    let mut lens = vec![0u8; size];
    let mut prev = 8;
    let mut i = 0;
    for _ in 0..max {
        if i == size {
            break;
        }
        let (len, n) = match tree.symbol(input)? {
            16 => (prev, 3 + input.get(2)?),
            17 => (0, 3 + input.get(3)?),
            18 => (0, 11 + input.get(7)?),
            k => (k as u8, 1),
        };
        if len != 0 {
            prev = len
        }
        if n > size - i {
            return Err("VP8L code repeat overrun");
        }
        lens[i..i + n].fill(len);
        i += n;
    }
    Prefix::build(&lens)
}

fn value(input: &mut Bits<'_>, code: usize) -> Result<usize> {
    if code < 4 {
        return Ok(code + 1);
    }
    let bits = (code - 2) / 2;
    Ok(((2 + (code & 1)) << bits) + input.get(bits)? + 1)
}

struct Tiles {
    data: Vec<Pixel>,
    cols: usize,
    bits: usize,
}
impl Tiles {
    fn read(input: &mut Bits<'_>, w: usize, h: usize, stop: &dyn Fn() -> bool) -> Result<Self> {
        let bits = input.get(3)? + 2;
        let cols = w.div_ceil(1 << bits);
        let mut data = vec![[0; 4]; cols * h.div_ceil(1 << bits)];
        entropy(input, cols, &mut data, false, stop)?;
        Ok(Self { data, cols, bits })
    }
    fn at(&self, x: usize, y: usize) -> Pixel {
        self.data[(y >> self.bits) * self.cols + (x >> self.bits)]
    }
}
fn group(p: Pixel) -> usize {
    u16::from_be_bytes([p[0], p[1]]) as usize
}
fn entropy(
    input: &mut Bits<'_>,
    w: usize,
    out: &mut [Pixel],
    main: bool,
    stop: &dyn Fn() -> bool,
) -> Result<()> {
    let cache_bits = if input.flag()? {
        let n = input.get(4)?;
        if !(1..=11).contains(&n) {
            return Err("Bad VP8L colour cache");
        }
        n
    } else {
        0
    };
    let mut cache = vec![[0; 4]; if cache_bits == 0 { 0 } else { 1 << cache_bits }];
    let meta = if main && input.flag()? {
        Some(Tiles::read(input, w, out.len() / w, stop)?)
    } else {
        None
    };
    let count = meta.as_ref().map_or(1, |t| {
        t.data.iter().copied().map(group).max().unwrap_or(0) + 1
    });
    // Bound work and storage even when a tiny meta image names a very high
    // group. Each group contains five codes with at most 512 direct entries.
    if count > 2048 {
        return Err("Too many VP8L code groups");
    }
    let mut groups = Vec::with_capacity(count);
    for _ in 0..count {
        if stop() {
            return Err("Image decoding cancelled");
        }
        groups.push([
            code(input, 280 + cache.len())?,
            code(input, 256)?,
            code(input, 256)?,
            code(input, 256)?,
            code(input, 40)?,
        ]);
    }
    let mut i = 0;
    let mut check = 0;
    let mut group_end = if count == 1 { out.len() } else { 0 };
    let mut codes = &groups[0];
    while i < out.len() {
        if i >= check {
            if stop() {
                return Err("Image decoding cancelled");
            }
            check = i + 16384;
        }
        // Literals use the same code group until the next tile or row.
        // A copy may jump over several of both.
        if i >= group_end {
            let tiles = meta.as_ref().unwrap();
            let x = i % w;
            let width = 1 << tiles.bits;
            codes = &groups[group(tiles.at(x, i / w))];
            group_end = i + (width - x % width).min(w - x);
        }
        let [green, red, blue, alpha, dist] = codes;
        let start = i;
        // Three codes of at most 15 bits always fit in one 57-bit
        // lookahead. Check the total consumed even on the last pixel.
        let word = input.peek();
        let (symbol, ng) = green.lookup(word)?;
        match symbol {
            v @ 0..=255 => {
                let (r, nr) = red.lookup(word >> ng)?;
                let (b, nb) = blue.lookup(word >> (ng + nr))?;
                input.skip(ng + nr + nb)?;
                out[i] = [r as u8, v as u8, b as u8, alpha.symbol(input)? as u8];
                i += 1;
            }
            v @ 256..=279 => {
                input.skip(ng)?;
                let n = value(input, v - 256)?;
                let symbol = dist.symbol(input)?;
                let back = distance(w, value(input, symbol)?);
                if back > i || n > out.len() - i {
                    return Err("Invalid VP8L back-reference");
                }
                if back == 1 {
                    let c = out[i - 1];
                    out[i..i + n].fill(c);
                } else if back >= n {
                    out.copy_within(i - back..i - back + n, i)
                } else {
                    for j in i..i + n {
                        out[j] = out[j - back]
                    }
                }
                i += n;
            }
            v => {
                input.skip(ng)?;
                out[i] = *cache.get(v - 280).ok_or("Invalid VP8L cache index")?;
                i += 1;
                continue;
            }
        }
        if cache_bits != 0 {
            for &[r, g, b, a] in &out[start..i] {
                let key = u32::from_be_bytes([a, r, g, b]).wrapping_mul(0x1e35a7bd);
                cache[(key >> (32 - cache_bits)) as usize] = [r, g, b, a];
            }
        }
    }
    Ok(())
}

#[inline]
fn add(a: Pixel, b: Pixel) -> Pixel {
    // Carry into bit seven within a byte, never into the next channel.
    // Restore the two high bits modulo 256 with XOR.
    const LOW: u32 = 0x7f7f7f7f;
    let a = u32::from_ne_bytes(a);
    let b = u32::from_ne_bytes(b);
    (((a & LOW) + (b & LOW)) ^ ((a ^ b) & !LOW)).to_ne_bytes()
}
#[inline]
fn avg(a: Pixel, b: Pixel) -> Pixel {
    // Drop the low bit of each difference before shifting all four.
    let a = u32::from_ne_bytes(a);
    let b = u32::from_ne_bytes(b);
    ((a & b) + (((a ^ b) & 0xfefefefe) >> 1)).to_ne_bytes()
}
const BLACK: Pixel = [0, 0, 0, 255];
#[inline(always)]
fn predict(mode: u8, l: Pixel, t: Pixel, tl: Pixel, tr: Pixel) -> Pixel {
    match mode {
        0 => BLACK,
        2 => t,
        3 => tr,
        4 => tl,
        5 => avg(avg(l, tr), t),
        6 => avg(l, tl),
        7 => avg(l, t),
        8 => avg(tl, t),
        9 => avg(t, tr),
        10 => avg(avg(l, tl), avg(t, tr)),
        11 => {
            let diff = |p: Pixel| -> u16 { (0..4).map(|i| p[i].abs_diff(tl[i]) as u16).sum() };
            if diff(l) <= diff(t) { t } else { l }
        }
        // Only one of the positive and negative deltas can be nonzero.
        12 => std::array::from_fn(|k| {
            l[k].saturating_add(t[k].saturating_sub(tl[k]))
                .saturating_sub(tl[k].saturating_sub(t[k]))
        }),
        13 => {
            let a = avg(l, t);
            std::array::from_fn(|k| {
                let v = a[k] as i16;
                (v + (v - tl[k] as i16) / 2).clamp(0, 255) as u8
            })
        }
        _ => l,
    }
}
enum Transform {
    Spatial(Tiles),
    Colour(Tiles),
    Green,
    Palette(Vec<Pixel>, usize),
}
impl Transform {
    fn apply(
        self,
        pixels: &mut [Pixel],
        w: usize,
        h: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<()> {
        let out = &mut pixels[..w * h];
        match self {
            Self::Spatial(tiles) => {
                out[0] = add(out[0], BLACK);
                for i in 1..w {
                    out[i] = add(out[i], out[i - 1])
                }
                for y in 1..h {
                    if stop() {
                        return Err("Image decoding cancelled");
                    }
                    let start = y * w;
                    out[start] = add(out[start], out[start - w]);
                    // Include the first pixel of this row as the wrapped
                    // top-right neighbour of the last pixel.
                    let (prefix, row) = out.split_at_mut(start + 1);
                    let above = &prefix[start - w..];
                    let mut left = above[w];
                    let width = 1 << tiles.bits;
                    for x in (0..w).step_by(width) {
                        let mode = tiles.at(x, y)[1];
                        let first = x.max(1) - 1;
                        let end = (x + width).min(w) - 1;
                        let dst = &mut row[first..end];
                        let src = &above[first..end + 2];
                        for (pixel, window) in dst.iter_mut().zip(src.windows(3)) {
                            let v = predict(mode, left, window[1], window[0], window[2]);
                            left = add(*pixel, v);
                            *pixel = left;
                        }
                    }
                }
            }
            Self::Colour(tiles) => {
                let delta = |a: u8, b: u8| ((a as i8 as i16 * b as i8 as i16) >> 5) as u8;
                for (y, row) in out.chunks_exact_mut(w).enumerate() {
                    if stop() {
                        return Err("Image decoding cancelled");
                    }
                    for (idx, line) in row.chunks_mut(1 << tiles.bits).enumerate() {
                        let [rb, gb, gr, _] = tiles.at(idx << tiles.bits, y);
                        for [r, g, b, _] in line {
                            *r = r.wrapping_add(delta(gr, *g));
                            *b = b.wrapping_add(delta(gb, *g)).wrapping_add(delta(rb, *r));
                        }
                    }
                }
            }
            Self::Green => {
                for block in out.chunks_mut(16384) {
                    if stop() {
                        return Err("Image decoding cancelled");
                    }
                    for [r, g, b, _] in block {
                        *r = r.wrapping_add(*g);
                        *b = b.wrapping_add(*g);
                    }
                }
            }
            Self::Palette(pal, shift) => {
                let mut colours = [[0; 4]; 256];
                colours[..pal.len()].copy_from_slice(&pal);
                if shift == 0 {
                    for row in out.chunks_exact_mut(w) {
                        if stop() {
                            return Err("Image decoding cancelled");
                        }
                        for pixel in row {
                            *pixel = colours[pixel[1] as usize];
                        }
                    }
                    return Ok(());
                }
                let pw = w.div_ceil(1 << shift);
                let bpp = 8 >> shift;
                // Expand the bundled green bytes backwards into the same allocation.
                for y in (0..h).rev() {
                    if stop() {
                        return Err("Image decoding cancelled");
                    }
                    for x in (0..w).rev() {
                        let green = out[y * pw + (x >> shift)][1] as usize;
                        let idx = (green >> ((x & ((1 << shift) - 1)) * bpp)) & ((1 << bpp) - 1);
                        out[y * w + x] = colours[idx];
                    }
                }
            }
        }
        Ok(())
    }
}
pub(super) fn stream(
    data: &[u8],
    width: usize,
    h: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Image> {
    let mut input = Bits::new(data);
    let mut list = Vec::new();
    let mut seen = [false; 4];
    let mut w = width;
    while input.flag()? {
        let id = input.get(2)?;
        if std::mem::replace(&mut seen[id], true) {
            return Err("Repeated VP8L transform");
        }
        let original = w;
        let transform = match id {
            0 => Transform::Spatial(Tiles::read(&mut input, w, h, stop)?),
            1 => Transform::Colour(Tiles::read(&mut input, w, h, stop)?),
            2 => Transform::Green,
            _ => {
                let n = input.get(8)? + 1;
                let mut pal = vec![[0; 4]; n];
                entropy(&mut input, n, &mut pal, false, stop)?;
                for i in 1..n {
                    pal[i] = add(pal[i], pal[i - 1])
                }
                let shift = match n {
                    1..=2 => 3,
                    3..=4 => 2,
                    5..=16 => 1,
                    _ => 0,
                };
                w = w.div_ceil(1 << shift);
                Transform::Palette(pal, shift)
            }
        };
        list.push((transform, original));
    }
    let mut out = Image::new(width, h, "WebP")?;
    entropy(&mut input, w, &mut out.pixels[..w * h], true, stop)?;
    for (op, tw) in list.into_iter().rev() {
        op.apply(&mut out.pixels, tw, h, stop)?
    }
    Ok(out)
}

pub(super) fn read(data: &[u8], stop: &dyn Fn() -> bool) -> Result<Image> {
    let Some((&0x2f, rest)) = data.split_first() else {
        return Err("Bad WebP lossless signature");
    };
    let hdr = rest.first_chunk::<4>().ok_or("Truncated VP8L header")?;
    let n = u32::from_le_bytes(*hdr) as usize;
    if n >> 29 != 0 {
        return Err("Unsupported VP8L version");
    }
    let (w, h) = ((n & 0x3fff) + 1, ((n >> 14) & 0x3fff) + 1);
    super::super::area(w, h)?;
    stream(&rest[4..], w, h, stop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_channels_never_share_carries_or_rounding_bits() {
        for x in 0..=255u8 {
            for y in 0..=255u8 {
                let a = [x, y, !x, 255];
                let b = [y, !x, !y, x];
                let left = [255, 0, x, y];
                assert_eq!(add(a, b), std::array::from_fn(|i| a[i].wrapping_add(b[i])));
                assert_eq!(
                    avg(a, b),
                    std::array::from_fn(|i| { ((u16::from(a[i]) + u16::from(b[i])) / 2) as u8 })
                );
                assert_eq!(
                    predict(12, left, a, b, BLACK),
                    std::array::from_fn(|i| {
                        (left[i] as i16 + a[i] as i16 - b[i] as i16).clamp(0, 255) as u8
                    })
                );
            }
        }
    }

    #[test]
    fn subtract_green_checks_cancellation_between_blocks() {
        let mut pixels = vec![[255, 2, 1, 42]; 16_385];
        let seen = std::cell::Cell::new(false);
        assert_eq!(
            Transform::Green.apply(&mut pixels, 5, 3277, &|| seen.replace(true)),
            Err("Image decoding cancelled")
        );
        assert_eq!(pixels[16_383], [1, 2, 3, 42]);
        assert_eq!(pixels[16_384], [255, 2, 1, 42]);
    }

    #[test]
    fn predictor_tiles_match_the_pixel_walk_across_short_rows_and_wrapped_neighbours() {
        for w in [1usize, 2, 3, 4, 7, 8, 9, 15, 32, 53] {
            let h = 19usize;
            let mut expected: Vec<Pixel> = (0..w * h)
                .map(|i| {
                    [
                        i as u8,
                        (i * 139) as u8,
                        i.abs_diff(92) as u8,
                        (i * 191) as u8,
                    ]
                })
                .collect();
            let mut actual = expected.clone();
            let cols: usize = w.div_ceil(4);
            let tiles = Tiles {
                bits: 2,
                cols,
                data: (0..h.div_ceil(4) * cols)
                    .map(|k| [0, (k % 14) as u8, 0, 255])
                    .collect(),
            };
            for i in 0..expected.len() {
                let pred = if i == 0 {
                    BLACK
                } else if i < w {
                    expected[i - 1]
                } else if i % w == 0 {
                    expected[i - w]
                } else {
                    predict(
                        tiles.at(i % w, i / w)[1],
                        expected[i - 1],
                        expected[i - w],
                        expected[i - w - 1],
                        expected[i - w + 1],
                    )
                };
                expected[i] = add(expected[i], pred);
            }
            Transform::Spatial(tiles)
                .apply(&mut actual, w, h, &|| false)
                .unwrap();
            assert_eq!(actual, expected, "width {w}");
        }
    }
}
