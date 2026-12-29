//! The PDF fax decoder needs a height. Probe successive prefixes of the
//! input's rows to measure the count, including any spurious extra rows
//! decoded from trailing zeros. A malformed row returns None, never a
//! partially recovered row with a separate damage count.
use super::{BLACK, EXTRA, Value, WHITE, decode};
use crate::{
    formats::pdf::{
        original_pdf_images::limited_fax,
        original_pdf_objects::{G3, G4, G32, fax_pattern, mutations, value},
    },
    original::Checks,
};
const MH: [&[u8]; 4] = [
    include_bytes!("../data/pdf_image/mh0"),
    include_bytes!("../data/pdf_image/mh1"),
    include_bytes!("../data/pdf_image/mh2"),
    include_bytes!("../data/pdf_image/mh3"),
];

fn rows(raw: &[u8], params: &Value, width: usize) -> Vec<u8> {
    let mut decoded = vec![];
    for n in 1..=128 {
        let Some(out) = decode(raw, params, width, n) else {
            break;
        };
        decoded = out;
    }
    decoded
}
fn params(k: i32, columns: usize, extra: &str) -> Value {
    value(&format!("<< /K {k} /Columns {columns} {extra} >>"))
}
fn mh_expected() -> Vec<u8> {
    let runs: &[&[usize]] = &[
        &[5, 70, 1, 2924],
        &[0, 2000, 1000],
        &[3000],
        &[1, 1, 64, 2934],
        &[2561, 439],
    ];
    let mut result = vec![];
    for &row in runs {
        let bits: Vec<_> = row
            .iter()
            .enumerate()
            .flat_map(|(i, n)| std::iter::repeat_n(i % 2 == 0, *n))
            .collect();
        assert_eq!(bits.len(), 3000);
        result.extend(
            bits.as_chunks::<8>()
                .0
                .iter()
                .map(|b| b.iter().fold(0u8, |x, &white| x << 1 | u8::from(white))),
        );
    }
    result
}
fn prefix_free(s: &str) -> bool {
    let mut codes: Vec<_> = s
        .split_ascii_whitespace()
        .chain(EXTRA.split_ascii_whitespace())
        .collect();
    codes.sort_unstable();
    codes.windows(2).all(|w| !w[1].starts_with(w[0]))
}
pub(crate) fn run(t: &mut Checks) {
    for (id, k, raw, extra) in [
        (4489, 0, G3, ""),
        (4490, 0, G3, "/EndOfLine true"),
        (4491, 1, G32, ""),
        (4492, -1, G4, ""),
        (4493, -1, G4, "/BlackIs1 true"),
    ] {
        let output = rows(raw, &params(k, 72, extra), 72);
        t.eq(
            id,
            (output.len() / 9, output),
            (20, fax_pattern(id == 4493)),
        );
    }
    t.eq(4494, rows(G4, &params(-1, 72, "/Rows 7"), 72).len() / 9, 7);
    t.eq(4495, limited_fax(50), Ok(5));
    t.ok(4496, rows(G4, &params(-1, 0, ""), 0).is_empty());
    t.ok(4497, prefix_free(WHITE) && prefix_free(BLACK));
    let expected = mh_expected();
    let args = |i: usize| {
        params(
            0,
            3000,
            &format!("/EncodedByteAlign {} /EndOfLine {}", i & 2 != 0, i & 1 != 0),
        )
    };
    for (i, raw) in MH.iter().enumerate() {
        let got = rows(raw, &args(i), 3000);
        t.eq(4498 + i, (got.len() / 375, &got), (5, &expected));
    }
    let mut id = 4502;
    for i in [2, 0, 3] {
        for zeros in [1, 2, 5, 64] {
            let mut raw = MH[i].to_vec();
            raw.resize(raw.len() + zeros, 0);
            let got = rows(&raw, &args(i), 3000);
            t.eq(id, (got.len() / 375, &got), (5, &expected));
            id += 1;
        }
    }
    // For no-throw cases convert the original byte allowance into a
    // height, respecting both limits of the bounded decoder.
    let probe = |k, c: usize, extra: &str, cap: usize, m: &[u8]| {
        let h = (cap / c.div_ceil(8)).min(65536).min(16 * 1024 * 1024 / c);
        std::hint::black_box(decode(m, &params(k, c, extra), c, h));
    };
    let mut ok = true;
    for (k, data) in [(-1, G4), (0, G3), (1, G32)] {
        ok &= mutations(data, |m| probe(k, 72, "", 100000, m));
    }
    t.ok(4542, ok);
    let garbage = [
        (0..=300).map(|i| (i * 37 + 11) as u8).collect(),
        vec![0; 50],
        vec![255; 50],
    ];
    let mut ok = true;
    for k in [-1, 0, 2] {
        for c in [1, 7, 1728] {
            for eol in [false, true] {
                for align in [false, true] {
                    let extra = format!("/EndOfLine {eol} /EncodedByteAlign {align}");
                    for g in &garbage {
                        ok &= std::panic::catch_unwind(|| probe(k, c, &extra, 200000, g)).is_ok();
                    }
                }
            }
        }
    }
    t.ok(4543, ok);
}
