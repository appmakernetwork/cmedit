//! Full-size IDCT. Each lane represents one independent column.
//! After the column pass the transpose turns each row into a lane.
//! Both passes share the scalar decoder's constants and rounding rules.
#[cfg(target_arch = "x86")]
use std::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

#[target_feature(enable = "avx2")]
#[inline]
fn transpose(r: [__m256i; 8]) -> [__m256i; 8] {
    let a0 = _mm256_unpacklo_epi32(r[0], r[1]);
    let a1 = _mm256_unpackhi_epi32(r[0], r[1]);
    let a2 = _mm256_unpacklo_epi32(r[2], r[3]);
    let a3 = _mm256_unpackhi_epi32(r[2], r[3]);
    let a4 = _mm256_unpacklo_epi32(r[4], r[5]);
    let a5 = _mm256_unpackhi_epi32(r[4], r[5]);
    let a6 = _mm256_unpacklo_epi32(r[6], r[7]);
    let a7 = _mm256_unpackhi_epi32(r[6], r[7]);
    let b0 = _mm256_unpacklo_epi64(a0, a2);
    let b1 = _mm256_unpackhi_epi64(a0, a2);
    let b2 = _mm256_unpacklo_epi64(a1, a3);
    let b3 = _mm256_unpackhi_epi64(a1, a3);
    let b4 = _mm256_unpacklo_epi64(a4, a6);
    let b5 = _mm256_unpackhi_epi64(a4, a6);
    let b6 = _mm256_unpacklo_epi64(a5, a7);
    let b7 = _mm256_unpackhi_epi64(a5, a7);
    [
        _mm256_permute2x128_si256::<0x20>(b0, b4),
        _mm256_permute2x128_si256::<0x20>(b1, b5),
        _mm256_permute2x128_si256::<0x20>(b2, b6),
        _mm256_permute2x128_si256::<0x20>(b3, b7),
        _mm256_permute2x128_si256::<0x31>(b0, b4),
        _mm256_permute2x128_si256::<0x31>(b1, b5),
        _mm256_permute2x128_si256::<0x31>(b2, b6),
        _mm256_permute2x128_si256::<0x31>(b3, b7),
    ]
}

#[target_feature(enable = "avx2")]
#[inline]
fn pass<const SHIFT: i32>(x: [__m256i; 8], bias: i32) -> [__m256i; 8] {
    super::butterfly(
        x,
        _mm256_set1_epi32(bias),
        |a, b| _mm256_add_epi32(a, b),
        |a, b| _mm256_sub_epi32(a, b),
        |a, k| _mm256_mullo_epi32(a, _mm256_set1_epi32(k)),
    )
    .map(|x| _mm256_srai_epi32::<SHIFT>(x))
}

#[target_feature(enable = "avx2")]
pub(super) fn block(c: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize) -> bool {
    let mut range = _mm256_setzero_si256();
    let rows = std::array::from_fn(|i| {
        // SAFETY: the chunks are exactly 128 bits and both conversions
        // are by value. No alignment or overread requirements.
        let (v, w) = unsafe {
            (
                std::mem::transmute::<[i16; 8], __m128i>(c.as_chunks::<8>().0[i]),
                std::mem::transmute::<[u16; 8], __m128i>(q.as_chunks::<8>().0[i]),
            )
        };
        let x = _mm256_mullo_epi32(_mm256_cvtepi16_epi32(v), _mm256_cvtepu16_epi32(w));
        range = _mm256_or_si256(range, _mm256_add_epi32(x, _mm256_set1_epi32(1024)));
        x
    });
    // Adding 1024 maps [-1024, 1023] to unsigned 11-bit values.
    // Outside that range rerun the whole block with i64 intermediates.
    // The largest absolute row sum of the butterfly is below 62,000.
    // Even with both biases, both pre-shift results fit in i32 for
    // this range (see fixed_point_bound_includes_both_rounding_biases).
    // Within a pass only low 32 bits matter until the arithmetic shift.
    if _mm256_testz_si256(range, _mm256_set1_epi32(!2047)) == 0 {
        return false;
    }
    let cols = pass::<11>(rows, 1 << 10);
    let pixels = pass::<18>(transpose(cols), (1 << 17) + (128 << 18));
    for (y, r) in transpose(pixels).into_iter().enumerate() {
        let s = _mm_packs_epi32(_mm256_castsi256_si128(r), _mm256_extracti128_si256::<1>(r));
        let bytes = _mm_packus_epi16(s, s);
        // SAFETY: both are 16-byte values with no invalid bit patterns.
        let line = unsafe { std::mem::transmute::<__m128i, [[u8; 8]; 2]>(bytes) };
        out[y * stride..y * stride + 8].copy_from_slice(&line[0]);
    }
    true
}
