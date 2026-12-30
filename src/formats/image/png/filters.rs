//! Whole channels of a pixel share a predictor, but never carry from
//! one channel to the next. Only complete, in-bounds pixels enter here.
use std::arch::x86_64::*;

/// Convert sixteen RGB pixels at a time. Each shuffle expands twelve
/// source bytes into four opaque pixels. The last shuffle reads only
/// the last twelve bytes, even at the end of the row.
#[target_feature(enable = "ssse3")]
pub(super) fn rgb(raw: &[u8], pixels: &mut [[u8; 4]]) {
    let select = _mm_setr_epi8(0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, -1);
    let alpha = _mm_set1_epi32(0xff00_0000u32 as i32);
    for (src, dst) in raw
        .as_chunks::<48>()
        .0
        .iter()
        .zip(pixels.as_chunks_mut::<16>().0)
    {
        // SAFETY: equally sized arrays of plain bytes and integer vectors
        // have no padding or invalid bit patterns. Neither cast borrows a
        // pointer with stricter alignment.
        let [a, b, c] = unsafe { std::mem::transmute::<[u8; 48], [__m128i; 3]>(*src) };
        let groups = [
            a,
            _mm_alignr_epi8::<12>(b, a),
            _mm_alignr_epi8::<8>(c, b),
            _mm_srli_si128::<4>(c),
        ];
        let rgba = groups.map(|v| _mm_or_si128(_mm_shuffle_epi8(v, select), alpha));
        // SAFETY: the destination has exactly the four expanded vectors' bytes.
        *dst = unsafe { std::mem::transmute::<[__m128i; 4], [[u8; 4]; 16]>(rgba) };
    }
}

#[target_feature(enable = "sse4.1")]
pub(super) fn paeth<const N: usize>(row: &mut [u8], previous: &[u8]) {
    let zero = _mm_setzero_si128();
    let mut left = zero;
    let mut corner = zero;
    for (p, up) in row
        .as_chunks_mut::<N>()
        .0
        .iter_mut()
        .zip(previous.as_chunks::<N>().0)
    {
        let widen = |x: &[u8; N]| {
            let mut d = [0; 8];
            d[..N].copy_from_slice(x);
            _mm_unpacklo_epi8(_mm_cvtsi64_si128(i64::from_le_bytes(d)), zero)
        };
        let above = widen(up);
        let low = _mm_min_epi16(left, above);
        let high = _mm_max_epi16(left, above);
        let t = _mm_sub_epi16(
            _mm_add_epi16(_mm_add_epi16(corner, corner), corner),
            _mm_add_epi16(left, above),
        );
        // Same two midpoint tests as the scalar Paeth routine. All
        // intermediate values are in -510..=765, so signed i16 is exact.
        let below_hi = _mm_blendv_epi8(low, corner, _mm_cmpgt_epi16(high, t));
        let pred = _mm_blendv_epi8(high, below_hi, _mm_cmpgt_epi16(t, low));
        // The byte add wraps the low channel byte and keeps its padding
        // zero. The next prediction reads precisely that wrapped value.
        left = _mm_add_epi8(widen(p), pred);
        corner = above;
        let bytes = _mm_cvtsi128_si64(_mm_packus_epi16(left, zero)).to_le_bytes();
        p.copy_from_slice(&bytes[..N]);
    }
}

#[target_feature(enable = "ssse3")]
pub(super) fn sub<const N: usize>(row: &mut [u8]) {
    let mut carry = _mm_setzero_si128();
    let indices: [u8; 16] = std::array::from_fn(|i| (16 - N + i % N) as u8);
    // SAFETY: all patterns are valid integer vectors.
    let shuffle = unsafe { std::mem::transmute::<[u8; 16], __m128i>(indices) };
    let n = row.len() / 16 * 16;
    for block in row.as_chunks_mut::<16>().0 {
        // SAFETY: the block supplies a complete unaligned 16-byte vector.
        let mut v = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
        // Sum preceding residuals in the same channel by doubling
        // the distance on each step. Carry the last N bytes in order
        // even if this vector ends part way through a pixel.
        if N == 1 {
            v = _mm_add_epi8(v, _mm_slli_si128::<1>(v));
        }
        if N <= 2 {
            v = _mm_add_epi8(v, _mm_slli_si128::<2>(v));
        }
        if N == 3 {
            v = _mm_add_epi8(v, _mm_slli_si128::<3>(v));
        }
        if N == 3 || N == 6 {
            v = _mm_add_epi8(v, _mm_slli_si128::<6>(v));
            v = _mm_add_epi8(v, _mm_slli_si128::<12>(v));
        } else {
            if N <= 4 {
                v = _mm_add_epi8(v, _mm_slli_si128::<4>(v));
            }
            v = _mm_add_epi8(v, _mm_slli_si128::<8>(v));
        }
        v = _mm_add_epi8(v, carry);
        carry = _mm_shuffle_epi8(v, shuffle);
        // SAFETY: the block has the same width and is uniquely borrowed.
        unsafe { _mm_storeu_si128(block.as_mut_ptr().cast(), v) };
    }
    for i in n.max(N)..row.len() {
        row[i] = row[i].wrapping_add(row[i - N]);
    }
}
