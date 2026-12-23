//! One core and four must agree on every file, damaged or not, although
//! they read it in a different order. The generated scans are long enough
//! to be surveyed in parts.
use super::{
    super::original_bands::{STREAMED, with_cores},
    document_samples, scaled, stored, tables,
};

struct Codes([(u16, u8); 256]);
impl Codes {
    fn new(bits: &[u8; 16], symbols: &[u8]) -> Self {
        let mut codes = [(0, 0); 256];
        let (mut code, mut at) = (0u16, 0);
        for (i, &n) in bits.iter().enumerate() {
            for _ in 0..n {
                codes[symbols[at] as usize] = (code, i as u8 + 1);
                code += 1;
                at += 1;
            }
            code <<= 1;
        }
        Self(codes)
    }
}
#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    word: u64,
    left: u32,
}
impl Writer {
    fn put(&mut self, value: u16, n: u8) {
        self.word = self.word << n | u64::from(value);
        self.left += u32::from(n);
        while self.left >= 8 {
            self.left -= 8;
            let byte = (self.word >> self.left) as u8;
            self.bytes.push(byte);
            if byte == 255 {
                self.bytes.push(0);
            }
        }
    }
    fn coded(&mut self, codes: &Codes, run: u8, value: i32) {
        let n = (32 - value.unsigned_abs().leading_zeros()) as u8;
        let (code, length) = codes.0[usize::from(run << 4 | n)];
        assert!(length > 0);
        self.put(code, length);
        let low = if value < 0 { value - 1 } else { value };
        self.put(low as u16 & ((1u32 << n) - 1) as u16, n);
    }
    fn align(&mut self) {
        if self.left > 0 {
            let n = 8 - self.left as u8;
            self.put((1 << n) - 1, n);
        }
    }
}

fn segment(file: &mut Vec<u8>, marker: u8, body: &[u8]) {
    file.extend([255, marker]);
    file.extend((body.len() as u16 + 2).to_be_bytes());
    file.extend(body);
}

/// A sequential file of pseudorandom blocks. Without `together` every
/// component has its own scan.
fn synthetic(
    (w, h): (usize, usize),
    sampling: &[(usize, usize)],
    restart: usize,
    together: bool,
) -> Vec<u8> {
    let mut file = vec![255, 216];
    segment(&mut file, 0xdb, &[&[0][..], &[3; 64]].concat());
    let mut frame = vec![8];
    frame.extend((h as u16).to_be_bytes());
    frame.extend((w as u16).to_be_bytes());
    frame.push(sampling.len() as u8);
    for (i, (x, y)) in sampling.iter().enumerate() {
        frame.extend([i as u8 + 1, (x << 4 | y) as u8, 0]);
    }
    segment(&mut file, 0xc0, &frame);
    let sets: [(u8, &[u8; 16], &[u8]); 4] = [
        (0, &tables::DC_LUMA_BITS, &tables::DC_LUMA_VALS),
        (1, &tables::DC_CHROMA_BITS, &tables::DC_CHROMA_VALS),
        (16, &tables::AC_LUMA_BITS, &tables::AC_LUMA_VALS),
        (17, &tables::AC_CHROMA_BITS, &tables::AC_CHROMA_VALS),
    ];
    for (id, bits, symbols) in sets {
        segment(&mut file, 0xc4, &[&[id], &bits[..], symbols].concat());
    }
    let codes = sets.map(|(_, bits, symbols)| Codes::new(bits, symbols));
    segment(&mut file, 0xdd, &(restart as u16).to_be_bytes());
    let mut seed = 0x9e37_79b9u32;
    let mut random = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % n
    };
    let single = sampling.len() == 1;
    let (mh, mv) = if single {
        (1, 1)
    } else {
        (
            sampling.iter().map(|s| s.0).max().unwrap(),
            sampling.iter().map(|s| s.1).max().unwrap(),
        )
    };
    let all: Vec<_> = (0..sampling.len()).collect();
    let scans: Vec<&[usize]> = if together {
        vec![&all]
    } else {
        all.chunks(1).collect()
    };
    for scan in scans {
        let mut header = vec![scan.len() as u8];
        for &i in scan {
            header.extend([i as u8 + 1, if i == 0 { 0 } else { 0x11 }]);
        }
        header.extend([0, 63, 0]);
        segment(&mut file, 0xda, &header);
        let lone = scan.len() == 1;
        let (cols, rows) = if lone {
            let (x, y) = if single { (1, 1) } else { sampling[scan[0]] };
            (
                (w * x).div_ceil(mh).div_ceil(8),
                (h * y).div_ceil(mv).div_ceil(8),
            )
        } else {
            (w.div_ceil(8 * mh), h.div_ceil(8 * mv))
        };
        let mut out = Writer::default();
        let mut level = [0i32; 4];
        for unit in 0..cols * rows {
            if restart != 0 && unit > 0 && unit % restart == 0 {
                out.align();
                out.bytes
                    .extend([255, 0xd0 + (unit / restart - 1) as u8 % 8]);
                level = [0; 4];
            }
            for &i in scan {
                let n = if lone {
                    1
                } else {
                    sampling[i].0 * sampling[i].1
                };
                let (dc, ac) = (&codes[usize::from(i > 0)], &codes[2 + usize::from(i > 0)]);
                for _ in 0..n {
                    let next = random(600) as i32 - 300;
                    out.coded(dc, 0, next - level[i]);
                    level[i] = next;
                    let mut k = 1;
                    loop {
                        // Occasionally a long run or a full last position.
                        let most = if random(9) == 0 { 40 } else { 5 };
                        let run = random(most) as usize;
                        if k + run > 63 || random(8) == 0 {
                            out.coded(ac, 0, 0);
                            break;
                        }
                        for _ in 0..run / 16 {
                            let (code, n) = ac.0[0xf0];
                            out.put(code, n);
                        }
                        let most = if random(20) == 0 { 10 } else { 4 };
                        let size = 1 + random(most);
                        let value = (1 << (size - 1)) + random(1 << (size - 1)) as i32;
                        out.coded(
                            ac,
                            (run % 16) as u8,
                            if random(2) == 0 { value } else { -value },
                        );
                        k += run + 1;
                        if k > 63 {
                            break;
                        }
                    }
                }
            }
        }
        out.align();
        file.extend(out.bytes);
    }
    file.extend([255, 217]);
    file
}

fn oriented(file: &[u8], orientation: u8) -> Vec<u8> {
    let mut body = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    body.extend([orientation, 0, 0, 0, 0, 0, 0]);
    let mut out = file[..2].to_vec();
    segment(&mut out, 0xe1, &body);
    out.extend(&file[2..]);
    out
}

type Pixels = (usize, usize, Vec<[u8; 4]>);
fn decode(file: &[u8], den: usize, cores: usize) -> (Result<Pixels, &'static str>, bool) {
    STREAMED.set(false);
    let image = with_cores(cores, || scaled(file, den, &|| false));
    (image.map(|i| (i.width, i.height, i.pixels)), STREAMED.get())
}

const LAYOUTS: [&[(usize, usize)]; 8] = [
    &[(2, 2), (1, 1), (1, 1)],
    &[(1, 1), (1, 1), (1, 1)],
    &[(2, 1), (1, 1), (1, 1)],
    &[(1, 2), (1, 1), (1, 1)],
    &[(4, 1), (1, 1), (2, 1)],
    &[(3, 2), (1, 1), (1, 1)],
    &[(2, 2)],
    &[(2, 2), (1, 1), (1, 1), (2, 2)],
];

#[test]
fn surveyed_scans_match_the_serial_reader_at_every_layout_scale_and_turn() {
    for (i, sampling) in LAYOUTS.into_iter().enumerate() {
        // Odd sizes leave partial blocks and MCUs at both edges.
        let file = synthetic((333, 277), sampling, 0, true);
        for den in [1, 2, 4, 8] {
            let (one, _) = decode(&file, den, 1);
            assert!(one.is_ok(), "{sampling:?} 1/{den} {:?}", one.err());
            for cores in [2, 3, 4] {
                let (many, split) = decode(&file, den, cores);
                assert!(many == one, "{sampling:?} 1/{den} on {cores}");
                assert!(split || cores == 2 && den != 8, "{sampling:?} 1/{den}");
            }
        }
        for turn in 2..=8 {
            let file = oriented(&file, turn);
            let den = [1, 2, 4, 8][(i + usize::from(turn)) % 4];
            assert!(decode(&file, den, 4).0 == decode(&file, den, 1).0);
        }
        let samples = |cores| with_cores(cores, || document_samples(&file, None, &|| false));
        assert!(samples(4).is_ok() && samples(4) == samples(1));
        let stored = |cores| with_cores(cores, || stored(&file, 2, &|| false).unwrap().pixels);
        assert!(stored(4) == stored(1));
    }
}

#[test]
fn restart_intervals_and_separate_scans_match_the_serial_reader() {
    for sampling in [LAYOUTS[0], LAYOUTS[1], LAYOUTS[6]] {
        for restart in [1, 7, 21, 64, 5000] {
            let file = synthetic((333, 277), sampling, restart, true);
            for den in [1, 8] {
                let (one, _) = decode(&file, den, 1);
                assert!(one.is_ok());
                let (many, split) = decode(&file, den, 4);
                assert!(many == one, "restart {restart} 1/{den}");
                assert!(split);
            }
        }
    }
    for sampling in [LAYOUTS[0], LAYOUTS[3], LAYOUTS[7]] {
        for restart in [0, 13] {
            let file = synthetic((333, 277), sampling, restart, false);
            let whole = synthetic((333, 277), sampling, restart, true);
            for den in [1, 2, 4, 8] {
                let (one, _) = decode(&file, den, 1);
                assert!(one.is_ok(), "{:?}", one.err());
                assert!(decode(&file, den, 4).0 == one, "1/{den}");
                for turn in [3, 6, 8] {
                    let file = oriented(&file, turn);
                    assert!(decode(&file, den, 4).0 == decode(&file, den, 1).0);
                }
            }
            // The blocks differ, but the shape must not.
            let (a, b) = (
                decode(&file, 1, 4).0.unwrap(),
                decode(&whole, 1, 4).0.unwrap(),
            );
            assert_eq!((a.0, a.1), (b.0, b.1));
        }
    }
}

#[test]
fn damaged_files_give_the_same_pixels_or_error_on_any_number_of_cores() {
    let mut files = vec![
        synthetic((200, 170), LAYOUTS[0], 0, true),
        synthetic((200, 170), LAYOUTS[6], 0, true),
        synthetic((200, 170), LAYOUTS[0], 9, true),
        synthetic((200, 170), LAYOUTS[0], 0, false),
    ];
    macro_rules! fixtures {
        ($($name:literal),*) => {$(
            files.push(include_bytes!(concat!("../../../../tests/fixtures/", $name)).to_vec());
        )*};
    }
    fixtures!(
        "images/jpegProgressive.jpg",
        "images/jpegProgRst.jpg",
        "images/separate.jpg",
        "thumb/prog420.jpg",
        "thumb/prog444.jpg"
    );
    let mut seed = 17usize;
    let mut random = move |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    for (index, file) in files.iter().enumerate() {
        for round in 0..60 {
            let mut bad = file.clone();
            match round % 4 {
                0 => bad.truncate(2 + random(file.len() - 2)),
                1 => {
                    // End early but keep the final marker.
                    bad.truncate(2 + random(file.len() - 2));
                    bad.extend([255, 217]);
                }
                2 => {
                    let at = random(bad.len());
                    bad[at] = random(256) as u8;
                }
                _ => {
                    let at = random(bad.len());
                    bad.insert(at, [0, 255, 0xd0, 0x55][random(4)]);
                }
            }
            let den = [1, 2, 8][round / 4 % 3];
            let one = decode(&bad, den, 1).0;
            for cores in [3, 4] {
                let many = decode(&bad, den, cores).0;
                assert!(
                    many == one,
                    "file {index} round {round}: {:?} and {:?}",
                    many.err(),
                    one.err()
                );
            }
        }
    }
}

#[test]
fn a_late_adobe_marker_still_decides_the_conversion_of_samples() {
    for sampling in [LAYOUTS[1], LAYOUTS[7]] {
        let file = synthetic((200, 170), sampling, 0, true);
        let with = |at: usize, transform: u8| {
            let mut out = file[..at].to_vec();
            segment(
                &mut out,
                0xee,
                &[&b"Adobe\0\x64\0\0\0\0"[..], &[transform]].concat(),
            );
            out.extend(&file[at..]);
            out
        };
        for transform in [0, 1] {
            let read = |file: &[u8]| with_cores(4, || document_samples(file, None, &|| false));
            let first = read(&with(2, transform)).unwrap();
            let last = read(&with(file.len() - 2, transform)).unwrap();
            assert!(first == last);
        }
    }
}
