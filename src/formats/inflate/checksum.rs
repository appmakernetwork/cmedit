//! CRC-32/IEEE for ZIP and PNG, and Adler-32 for zlib streams. Both
//! functions accept a running state so arbitrary input splits are valid.
#[cfg(target_arch = "x86")]
use std::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

// The reflected CRC recurrence divides by x modulo x * 0xedb88320 + 1.
// Starting at one gives x^(-n), the multiplier for a shift of n bits.
const fn advance(n: usize) -> i64 {
    let mut state = 1u32;
    let mut i = 0;
    while i < n {
        state = (state >> 1) ^ if state & 1 != 0 { 0xedb88320 } else { 0 };
        i += 1;
    }
    state as i64
}

#[inline]
#[target_feature(enable = "pclmulqdq")]
fn fold(acc: __m128i, shift: __m128i, next: __m128i) -> __m128i {
    let low = _mm_clmulepi64_si128::<0x00>(acc, shift);
    let high = _mm_clmulepi64_si128::<0x11>(acc, shift);
    _mm_xor_si128(next, _mm_xor_si128(low, high))
}

#[inline]
#[target_feature(enable = "sse2")]
fn load(bytes: &[u8; 16]) -> __m128i {
    // SAFETY: the array supplies exactly 16 bytes. No alignment required.
    unsafe { _mm_loadu_si128(bytes.as_ptr().cast()) }
}

#[target_feature(enable = "pclmulqdq")]
pub(super) fn crc(state: u32, data: &[u8]) -> u32 {
    // Four independent polynomials in flight. Folding a 128-bit value
    // over 512 bits advances its low half by 512 bits and its high half
    // by 448. Delay reduction until there is just one vector left.
    let stride = _mm_set_epi64x(const { advance(448) }, const { advance(512) });
    let step = _mm_set_epi64x(const { advance(64) }, const { advance(128) });
    let (blocks, tail) = data.as_chunks::<64>();
    let Some((first, rest)) = blocks.split_first() else {
        return super::crc_portable(state, data);
    };
    let a = first.as_chunks::<16>().0;
    let mut v0 = _mm_xor_si128(load(&a[0]), _mm_cvtsi32_si128(state as i32));
    let mut v1 = load(&a[1]);
    let mut v2 = load(&a[2]);
    let mut v3 = load(&a[3]);
    for bytes in rest {
        let d = bytes.as_chunks::<16>().0;
        v0 = fold(v0, stride, load(&d[0]));
        v1 = fold(v1, stride, load(&d[1]));
        v2 = fold(v2, stride, load(&d[2]));
        v3 = fold(v3, stride, load(&d[3]));
    }
    let mut acc = fold(fold(fold(v0, step, v1), step, v2), step, v3);
    let (vectors, tail) = tail.as_chunks::<16>();
    for v in vectors {
        acc = fold(acc, step, load(v));
    }
    // SAFETY: every 128-bit pattern is valid as a byte array, and x86
    // lays out the low polynomial coefficients in the first byte.
    let last = unsafe { std::mem::transmute::<__m128i, [u8; 16]>(acc) };
    super::crc_portable(super::crc_portable(0, &last), tail)
}

#[target_feature(enable = "avx2")]
pub(super) fn adler(seed: u32, data: &[u8]) -> u32 {
    let mut a = seed & 65535;
    let mut b = seed >> 16;
    let (groups, tail) = data.as_chunks::<32>();
    let zero = _mm256_setzero_si256();
    let weights = _mm256_setr_epi8(
        32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17, 16, 15, 14, 13, 12, 11, 10,
        9, 8, 7, 6, 5, 4, 3, 2, 1,
    );
    let ones = _mm256_set1_epi16(1);
    // 5,536 bytes keeps the unmodulated second sum within u32 even
    // for all-255 input. Each pair in maddubs is at most 63*255.
    for batch in groups.chunks(5536 / 32) {
        let (mut total, mut prior, mut weighted) = (zero, zero, zero);
        for block in batch {
            // SAFETY: the array is a complete, possibly unaligned vector.
            let bytes = unsafe { _mm256_loadu_si256(block.as_ptr().cast()) };
            // Each earlier group's sum contributes 32 times to B.
            prior = _mm256_add_epi32(prior, total);
            total = _mm256_add_epi32(total, _mm256_sad_epu8(bytes, zero));
            let pairs = _mm256_maddubs_epi16(bytes, weights);
            weighted = _mm256_add_epi32(weighted, _mm256_madd_epi16(pairs, ones));
        }
        let sum = |v: __m256i| {
            // SAFETY: all integer bit patterns are valid.
            let lanes = unsafe { std::mem::transmute::<__m256i, [u32; 8]>(v) };
            lanes.into_iter().sum::<u32>()
        };
        b = (b
            + 32 * batch.len() as u32 * a
            + sum(_mm256_add_epi32(weighted, _mm256_slli_epi32::<5>(prior))))
            % 65521;
        a = (a + sum(total)) % 65521;
    }
    super::adler_portable(b << 16 | a, tail)
}

#[cfg(test)]
mod tests {
    use crate::formats::inflate::{adler_portable, adler32, crc_portable, crc_update};
    #[test]
    fn checksums_agree_at_vector_and_batch_boundaries() {
        let mut seed = 0x26c06017u32;
        let mut bytes = vec![0u8; 131100];
        for b in &mut bytes {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (seed >> 17) as u8;
        }
        for which in 0..3 {
            if which > 0 {
                bytes.fill(if which == 1 { 255 } else { 0 });
            }
            for n in (0..=512).chain([
                1024, 4095, 5535, 5536, 5537, 5552, 5553, 11072, 65535, 65536, 131072,
            ]) {
                let off = n % 19;
                let data = &bytes[off..off + n];
                let mid = n * 3 / 5;
                let crc = crc_portable(seed, data);
                let adler = adler_portable(seed, data);
                assert_eq!(crc_update(seed, data), crc, "{n} bytes");
                assert_eq!(adler32(seed, data), adler, "{n} bytes");
                assert_eq!(
                    crc_update(crc_update(seed, &data[..mid]), &data[mid..]),
                    crc
                );
                assert_eq!(adler32(adler32(seed, &data[..mid]), &data[mid..]), adler);
            }
        }
    }
}
