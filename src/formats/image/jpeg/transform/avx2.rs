//! Full-size IDCT in 16-bit lanes. The butterfly is written out as four
//! rotations per output, each an exact 32-bit sum of 16-bit products, so
//! both passes match the scalar decoder's constants and rounding rules.
//! Colour conversion uses the same fixed-point weights reduced mod 2^16.
#[cfg(target_arch = "x86")]
use std::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

/// Each input holds eight independent lanes of two 16-bit samples:
/// (x0,x4), (x1,x5), (x2,x6) and (x3,x7).
#[target_feature(enable = "avx2")]
#[inline]
fn pass<const SHIFT: i32>([x04, x15, x26, x37]: [__m256i; 4], bias: i32) -> [__m256i; 8] {
    // The two halves of a pair, in memory order, for one multiply-add.
    #[target_feature(enable = "avx2")]
    #[inline]
    fn dot(x: __m256i, a: i16, b: i16) -> __m256i {
        let pair = (a as u16 as u32) | (b as u16 as u32) << 16;
        _mm256_madd_epi16(x, _mm256_set1_epi32(pair as i32))
    }
    let bias = _mm256_set1_epi32(bias);
    let e0 = _mm256_add_epi32(dot(x04, 8192, 8192), bias);
    let e1 = _mm256_add_epi32(dot(x04, 8192, -8192), bias);
    let e2 = dot(x26, 4433, 4433 - 15137);
    let e3 = dot(x26, 4433 + 6270, 4433);
    let a = [
        _mm256_add_epi32(e0, e3),
        _mm256_add_epi32(e1, e2),
        _mm256_sub_epi32(e1, e2),
        _mm256_sub_epi32(e0, e3),
    ];
    // Collected weights of the shared rotations in super::butterfly.
    const R: i32 = 9633;
    const P: i32 = -7373;
    const Q: i32 = -20995;
    const S: i32 = R - 16069;
    const T: i32 = R - 3196;
    const fn w(v: i32) -> i16 {
        assert!(v >= i16::MIN as i32 && v <= i16::MAX as i32);
        v as i16
    }
    const B: [[i16; 4]; 4] = [
        [w(12299 + P + T), w(T), w(R), w(P + R)],
        [w(R), w(Q + R), w(25172 + Q + S), w(S)],
        [w(T), w(16819 + Q + T), w(Q + R), w(R)],
        [w(P + R), w(R), w(S), w(2446 + P + S)],
    ];
    let b = [0, 1, 2, 3].map(|i| {
        let [x1, x5, x3, x7] = B[i];
        _mm256_add_epi32(dot(x15, x1, x5), dot(x37, x3, x7))
    });
    let sum = |i: usize| _mm256_srai_epi32::<SHIFT>(_mm256_add_epi32(a[i], b[i]));
    let difference = |i: usize| _mm256_srai_epi32::<SHIFT>(_mm256_sub_epi32(a[i], b[i]));
    [
        sum(0),
        sum(1),
        sum(2),
        sum(3),
        difference(3),
        difference(2),
        difference(1),
        difference(0),
    ]
}

/// Transpose the first pass and pair its columns for the second. Every
/// input fits in 16 bits (see fixed_point_bound_includes_both_rounding_biases).
#[target_feature(enable = "avx2")]
#[inline]
fn turn(r: [__m256i; 8]) -> [__m256i; 4] {
    let [a, b, c, d] = [0, 1, 2, 3].map(|i| {
        let low = _mm256_permute2x128_si256::<0x20>(r[i], r[i + 4]);
        let high = _mm256_permute2x128_si256::<0x31>(r[i], r[i + 4]);
        _mm256_blend_epi16::<0xaa>(low, _mm256_slli_epi32::<16>(high))
    });
    let ab = _mm256_unpacklo_epi32(a, b);
    let cd = _mm256_unpacklo_epi32(c, d);
    let ef = _mm256_unpackhi_epi32(a, b);
    let gh = _mm256_unpackhi_epi32(c, d);
    [
        _mm256_unpacklo_epi64(ab, cd),
        _mm256_unpackhi_epi64(ab, cd),
        _mm256_unpacklo_epi64(ef, gh),
        _mm256_unpackhi_epi64(ef, gh),
    ]
}

#[target_feature(enable = "avx2")]
pub(super) fn block(c: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize) -> bool {
    let top = _mm256_set1_epi16(1024);
    let mut bad = _mm256_setzero_si256();
    // Two coefficient rows in each vector.
    let rows: [__m256i; 4] = std::array::from_fn(|i| {
        // SAFETY: the chunks are exactly 256 bits and both conversions
        // are by value. No alignment or overread requirements.
        let (v, w) = unsafe {
            (
                std::mem::transmute::<[i16; 16], __m256i>(c.as_chunks::<16>().0[i]),
                std::mem::transmute::<[u16; 16], __m256i>(q.as_chunks::<16>().0[i]),
            )
        };
        let x = _mm256_mullo_epi16(v, w);
        // The signed high half must extend the low half's sign. A step
        // of 32768 or more would be read as negative, so reject its top
        // bit too. Adding 1024 maps [-1024, 1023] to 11-bit values.
        let wide = _mm256_xor_si256(_mm256_mulhi_epi16(v, w), _mm256_srai_epi16::<15>(x));
        let sign = _mm256_and_si256(w, _mm256_set1_epi16(i16::MIN));
        let over = _mm256_and_si256(_mm256_add_epi16(x, top), _mm256_set1_epi16(!2047));
        bad = _mm256_or_si256(bad, _mm256_or_si256(_mm256_or_si256(wide, sign), over));
        x
    });
    // Outside that range rerun the whole block with i64 intermediates.
    // The largest absolute row sum of the butterfly is below 62,000.
    // Even with both biases, every 32-bit sum before a shift is exact
    // and the first pass stays within 16 bits
    // (see fixed_point_bound_includes_both_rounding_biases).
    if _mm256_testz_si256(bad, bad) == 0 {
        return false;
    }
    // Rows i and i+4 are in the same half of rows[i/2] and rows[i/2+2].
    // Spread the halves of each row over both lanes, then interleave.
    let pair = |a: __m256i, b: __m256i| {
        [
            _mm256_unpacklo_epi16(
                _mm256_permute4x64_epi64::<0b0001_0000>(a),
                _mm256_permute4x64_epi64::<0b0001_0000>(b),
            ),
            _mm256_unpacklo_epi16(
                _mm256_permute4x64_epi64::<0b0011_0010>(a),
                _mm256_permute4x64_epi64::<0b0011_0010>(b),
            ),
        ]
    };
    let [x04, x15] = pair(rows[0], rows[2]);
    let [x26, x37] = pair(rows[1], rows[3]);
    let cols = pass::<11>([x04, x15, x26, x37], 1 << 10);
    let r = pass::<18>(turn(cols), (1 << 17) + (128 << 18));
    // Every vector now holds one output column. Saturation clamps the
    // samples. Gather four bytes for each row from either half.
    let order = _mm256_broadcastsi128_si256(_mm_setr_epi8(
        0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15,
    ));
    let half = |i: usize| {
        let bytes = _mm256_packus_epi16(
            _mm256_packs_epi32(r[i], r[i + 1]),
            _mm256_packs_epi32(r[i + 2], r[i + 3]),
        );
        _mm256_shuffle_epi8(bytes, order)
    };
    let (left, right) = (half(0), half(4));
    // SAFETY: the types have the same size and no invalid bit patterns.
    let lines = unsafe {
        std::mem::transmute::<[__m256i; 2], [[[[u8; 8]; 2]; 2]; 2]>([
            _mm256_unpacklo_epi32(left, right),
            _mm256_unpackhi_epi32(left, right),
        ])
    };
    for y in 0..8 {
        let line = &lines[y / 2 % 2][y / 4][y % 2];
        out[y * stride..y * stride + 8].copy_from_slice(line);
    }
    true
}

/// Convert whole groups of sixteen pixels and return how many were done.
/// Every weight is split into a multiple of 65536, applied by plain
/// addition, and a remainder that fits a signed 16-bit multiplication.
#[target_feature(enable = "avx2")]
pub(super) fn rgba(y: &[u8], cb: &[u8], cr: &[u8], dst: &mut [[u8; 4]]) -> usize {
    let centre = _mm256_set1_epi16(128);
    let load = |v: &[u8; 16]| {
        // SAFETY: a 16-byte value conversion with no invalid patterns.
        _mm256_cvtepu8_epi16(unsafe { std::mem::transmute::<[u8; 16], __m128i>(*v) })
    };
    // (k * v + 32768) >> 16: the rounding carry is bit 15 of the product.
    let scale = |v: __m256i, k: i16| {
        let k = _mm256_set1_epi16(k);
        _mm256_add_epi16(
            _mm256_mulhi_epi16(v, k),
            _mm256_srli_epi16::<15>(_mm256_mullo_epi16(v, k)),
        )
    };
    let groups = y
        .as_chunks::<16>()
        .0
        .iter()
        .zip(cb.as_chunks::<16>().0)
        .zip(cr.as_chunks::<16>().0)
        .zip(dst.as_chunks_mut::<16>().0);
    let mut done = 0;
    for (((y, cb), cr), dst) in groups {
        let y = load(y);
        let b = _mm256_sub_epi16(load(cb), centre);
        let r = _mm256_sub_epi16(load(cr), centre);
        // 91881 = 65536 + 26345 and 116130 = 2 * 65536 - 14942.
        let red = _mm256_add_epi16(_mm256_add_epi16(y, r), scale(r, 26345));
        let twice = _mm256_add_epi16(b, b);
        let blue = _mm256_add_epi16(_mm256_add_epi16(y, twice), scale(b, -14942));
        // -22554 and -46802 = -65536 + 18734, summed before rounding.
        let weights = _mm256_set1_epi32((-22554i16 as u16 as u32 | 18734 << 16) as i32);
        let half = _mm256_set1_epi32(32768);
        let part = |pair| {
            let sum = _mm256_add_epi32(_mm256_madd_epi16(pair, weights), half);
            _mm256_srai_epi32::<16>(sum)
        };
        let mix = _mm256_packs_epi32(
            part(_mm256_unpacklo_epi16(b, r)),
            part(_mm256_unpackhi_epi16(b, r)),
        );
        let green = _mm256_add_epi16(_mm256_sub_epi16(y, r), mix);
        // Saturate to bytes, then interleave the four channels.
        let rb = _mm256_packus_epi16(red, blue);
        let ga = _mm256_packus_epi16(green, _mm256_set1_epi16(255));
        let rg = _mm256_unpacklo_epi8(rb, ga);
        let ba = _mm256_unpackhi_epi8(rb, ga);
        let low = _mm256_unpacklo_epi16(rg, ba);
        let high = _mm256_unpackhi_epi16(rg, ba);
        // SAFETY: the same size, and every bit pattern is a valid pixel.
        *dst = unsafe {
            std::mem::transmute::<[__m256i; 2], [[u8; 4]; 16]>([
                _mm256_permute2x128_si256::<0x20>(low, high),
                _mm256_permute2x128_si256::<0x31>(low, high),
            ])
        };
        done += 16;
    }
    done
}
