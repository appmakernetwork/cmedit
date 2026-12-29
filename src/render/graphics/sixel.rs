//! DEC sixel output using CMeDit's 6 × 7 × 6 colour cube.
//! Build sparse colour planes for one six-row band. Each pixel is
//! sampled once, even when the source is a magnified document view.
use std::fmt::Write;

const COLORS: usize = 6 * 7 * 6;
const TRANSPARENT: u8 = 255;

fn index([r, g, b, a]: [u8; 4]) -> u8 {
    if a < 128 {
        return TRANSPARENT;
    }
    let q = |v: u8, levels: u16| ((u16::from(v) * levels + 127) / 255) as u8;
    (q(r, 5) * 7 + q(g, 6)) * 6 + q(b, 5)
}

fn repeat(out: &mut String, bits: u8, n: usize) {
    let ch = char::from(63 + bits);
    if n <= 3 {
        out.extend(std::iter::repeat_n(ch, n))
    } else {
        let _ = write!(out, "!{n}{ch}");
    }
}

fn plane(out: &mut String, width: usize, columns: &[u32]) {
    let mut x = 0;
    let mut run = 0;
    let mut prev = 0;
    for &entry in columns {
        let at = (entry >> 6) as usize;
        let bits = (entry & 63) as u8;
        if at != x || bits != prev {
            repeat(out, prev, run);
            repeat(out, 0, at - x);
            prev = bits;
            run = 0;
        }
        run += 1;
        x = at + 1;
    }
    repeat(out, prev, run);
    repeat(out, 0, width - x);
}

pub(in crate::render) fn encode(
    out: &mut String,
    w: usize,
    h: usize,
    pixel: impl Fn(usize, usize) -> [u8; 4],
) {
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{w};{h}");
    let header = out.len();
    let mut used = [false; COLORS];
    let mut band = vec![[TRANSPARENT; 6]; w];
    // Each nontransparent pixel can create at most one entry. The low
    // six bits are its vertical mask and the rest are the column index.
    let mut columns = vec![0u32; 6 * w];
    for y in (0..h).step_by(6) {
        if y > 0 {
            out.push('-')
        }
        let rows = 6.min(h - y);
        let mut ends = [0usize; COLORS];
        for k in 0..rows {
            for (x, col) in band.iter_mut().enumerate() {
                let c = index(pixel(x, y + k));
                col[k] = c;
                if c != TRANSPARENT {
                    ends[c as usize] += 1;
                }
            }
        }
        let mut from = [0usize; COLORS];
        let mut next = 0;
        for (start, count) in from.iter_mut().zip(&mut ends) {
            *start = next;
            next += *count;
            *count = *start;
        }
        for (x, col) in band.iter().enumerate() {
            for (k, &c) in col[..rows].iter().enumerate() {
                if c == TRANSPARENT {
                    continue;
                }
                let end = &mut ends[c as usize];
                let bit = 1 << k;
                if *end > from[c as usize] && columns[*end - 1] >> 6 == x as u32 {
                    columns[*end - 1] |= bit;
                } else {
                    columns[*end] = ((x as u32) << 6) | bit;
                    *end += 1;
                }
            }
        }
        let mut first = true;
        for i in 0..COLORS {
            if from[i] == ends[i] {
                continue;
            }
            used[i] = true;
            if !first {
                out.push('$')
            }
            first = false;
            let _ = write!(out, "#{i}");
            plane(out, w, &columns[from[i]..ends[i]]);
        }
    }
    // Put definitions before all the colour selections without retaining a
    // second full frame of palette indices or scanning the source twice.
    let mut palette = String::new();
    for (i, seen) in used.into_iter().enumerate() {
        if seen {
            let _ = write!(
                palette,
                "#{i};2;{};{};{}",
                i / 42 * 20,
                i / 6 % 7 * 100 / 6,
                i % 6 * 20
            );
        }
    }
    out.insert_str(header, &palette);
    out.push_str("\x1b\\");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_edge_alpha_and_codec_framing() {
        let mut out = "prefix".to_string();
        encode(&mut out, 2, 2, |x, y| {
            [255, 0, 0, if x == y { 128 } else { 127 }]
        });
        assert_eq!(out, "prefix\x1bP0;1;0q\"1;1;2;2#210;2;100;0;0#210@A\x1b\\");
        let mut blanks = String::new();
        encode(&mut blanks, 25, 13, |_, _| [0; 4]);
        assert_eq!(blanks, "\x1bP0;1;0q\"1;1;25;13--\x1b\\");
    }

    #[test]
    fn all_palette_entries_round_trip_through_their_registers() {
        for i in 0..COLORS {
            let rgb = [
                (i / 42 * 51) as u8,
                (i / 6 % 7 * 255 / 6) as u8,
                (i % 6 * 51) as u8,
                255,
            ];
            assert_eq!(index(rgb) as usize, i);
        }
    }

    #[test]
    #[ignore = "make parity-sixel builds the original encoder"]
    fn reference_frames() {
        let path = format!("target/sixel-{}.rgba", std::process::id());
        let mut n = 0;
        for (w, h) in [
            (1, 1),
            (2, 2),
            (3, 6),
            (9, 7),
            (252, 12),
            (83, 31),
            (513, 4),
            (1000, 17),
            (128, 96),
        ] {
            for mode in 0..4 {
                let mut seed = 123456789u32;
                let rgba: Vec<[u8; 4]> = (0..w * h)
                    .map(|p| {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        match mode {
                            0 => [255, 0, 0, 255],
                            1 => seed.to_le_bytes(),
                            2 => {
                                let i = p % 252;
                                [
                                    (i / 42 * 51) as u8,
                                    (i / 6 % 7 * 255 / 6) as u8,
                                    (i % 6 * 51) as u8,
                                    255,
                                ]
                            }
                            _ => [32, 201, 57, [0, 127, 128, 255][(p / 9) % 4]],
                        }
                    })
                    .collect();
                std::fs::write(&path, rgba.as_flattened()).unwrap();
                let mut out = String::new();
                encode(&mut out, w, h, |x, y| rgba[y * w + x]);
                let check = std::process::Command::new("target/hs-oracle")
                    .args(["sixel", &path, &w.to_string(), &h.to_string()])
                    .output()
                    .unwrap();
                assert!(
                    check.status.success(),
                    "{}",
                    String::from_utf8_lossy(&check.stderr)
                );
                assert!(out.as_bytes() == check.stdout, "{w}x{h} mode {mode}");
                n += 1;
            }
        }
        std::fs::remove_file(path).unwrap();
        println!("{n} sixel byte streams match Cmedit.Gfx");
    }
}
