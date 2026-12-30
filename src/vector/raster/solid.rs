//! Apply one color to a row of coverage, including sparse plot strokes.
//! The scalar blend remains the definition for tails and translucent
//! backdrops. Reset the complete row for the next path.
use super::{Blend, Pixel};

#[inline]
pub(super) fn paint(
    weights: &mut [f32],
    dst: &mut [Pixel],
    color: Pixel,
    opacity: f32,
    blend: Blend,
) {
    debug_assert_eq!(weights.len(), dst.len());
    #[cfg(target_arch = "x86_64")]
    let first = if weights.len() >= 8
        && blend == Blend::Normal
        && opacity > 0.
        && opacity.is_finite()
        && std::is_x86_feature_detected!("avx2")
    {
        // SAFETY: the CPU supports AVX2. The implementation operates
        // only on complete groups of eight samples and pixels.
        unsafe { wide(weights, dst, color, opacity) }
    } else {
        0
    };
    #[cfg(not(target_arch = "x86_64"))]
    let first = 0;
    for (v, d) in weights[first..].iter_mut().zip(&mut dst[first..]) {
        let weight = std::mem::take(v);
        if weight > 0. {
            blend.over(d, color, weight * opacity);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn wide(weights: &mut [f32], pixels: &mut [Pixel], color: Pixel, opacity: f32) -> usize {
    use std::arch::x86_64::*;
    let blocks = weights.as_chunks_mut::<8>().0;
    let low = _mm256_set1_epi32(0x00ff00ff);
    let opaque = _mm256_set1_epi32(0xff000000u32 as i32);
    let half = _mm256_set1_ps(0.5f32.next_down());
    let mul = _mm256_set1_ps(opacity);
    let max = _mm256_set1_ps(1.);
    let alpha = _mm256_set1_ps(color[3] as f32);
    let all = _mm256_set1_epi16(255);
    let bias = _mm256_set1_epi16(128);
    let divisor = _mm256_set1_epi16(257);
    let fill = _mm256_set1_epi32(i32::from_le_bytes(color));
    let src_rb = _mm256_and_si256(fill, low);
    let src_ga = _mm256_or_si256(_mm256_srli_epi16::<8>(fill), _mm256_set1_epi32(0x00ff0000));
    for (w, d) in blocks.iter_mut().zip(pixels.as_chunks_mut::<8>().0) {
        // SAFETY: equal-size, padding-free arrays of the same lanes.
        let vals = unsafe { std::mem::transmute::<[f32; 8], __m256>(*w) };
        let positive = _mm256_cmp_ps::<_CMP_GT_OQ>(vals, _mm256_setzero_ps());
        if _mm256_movemask_ps(positive) != 0 {
            // SAFETY: every bit pattern represents eight complete pixels.
            let base = unsafe { std::mem::transmute::<[Pixel; 8], __m256i>(*d) };
            if _mm256_testc_si256(base, opaque) != 0 {
                // Apply coverage to source alpha in exactly the same
                // order as Blend::over, including half-byte rounding.
                let a = _mm256_and_ps(_mm256_min_ps(_mm256_mul_ps(vals, mul), max), positive);
                let scale = _mm256_cvttps_epi32(_mm256_add_ps(_mm256_mul_ps(a, alpha), half));
                let scale = _mm256_or_si256(scale, _mm256_slli_epi32::<16>(scale));
                let inv = _mm256_sub_epi16(all, scale);
                // Each weighted channel sum x is in 0..=65025. On that
                // interval ((x+128)*257)>>16 is exactly (x+127)/255.
                let combine = |a, b| {
                    _mm256_mulhi_epu16(
                        _mm256_add_epi16(
                            bias,
                            _mm256_add_epi16(
                                _mm256_mullo_epi16(a, inv),
                                _mm256_mullo_epi16(b, scale),
                            ),
                        ),
                        divisor,
                    )
                };
                let rb = combine(_mm256_and_si256(base, low), src_rb);
                let ga = combine(_mm256_srli_epi16::<8>(base), src_ga);
                let out = _mm256_or_si256(rb, _mm256_slli_epi16::<8>(ga));
                // SAFETY: the same whole-pixel conversion in reverse.
                *d = unsafe { std::mem::transmute::<__m256i, [Pixel; 8]>(out) };
            } else {
                for (dst, &weight) in d.iter_mut().zip(w.iter()) {
                    if weight > 0. {
                        Blend::Normal.over(dst, color, weight * opacity);
                    }
                }
            }
        }
        *w = [0.; 8];
    }
    blocks.len() * 8
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_match_scalar_coverage_and_clear_the_tail() {
        for x in 0..=65025 {
            assert_eq!(((x + 128) * 257) >> 16, (x + 127) / 255);
        }
        for n in [0, 1, 7, 8, 9, 15, 17, 21, 29, 65, 512, 1031] {
            let source: Vec<Pixel> = (0..n)
                .map(|i| {
                    [
                        (25 * i) as u8,
                        ((i * 91) ^ 36) as u8,
                        0,
                        if i % 29 == 26 { 101 } else { 255 },
                    ]
                })
                .collect();
            for opacity in [0.03, 0.5, 1.] {
                for alpha in [0, 1, 53, 102, 205, 254, 255] {
                    let color = [219, 0, 255, alpha];
                    let mut mask: Vec<f32> = (0..n)
                        .map(|i| match i % 73 {
                            0..=13 => 0.,
                            14 => -0.1,
                            15 => 1.1,
                            16 => f32::NAN,
                            _ => ((i % 256) as f32 + 0.5) / 255.,
                        })
                        .collect();
                    let mut expected = source.clone();
                    for (dst, &w) in expected.iter_mut().zip(&mask) {
                        if w > 0. {
                            Blend::Normal.over(dst, color, w * opacity);
                        }
                    }
                    let mut got = source.clone();
                    paint(&mut mask, &mut got, color, opacity, Blend::Normal);
                    assert_eq!(got, expected);
                    assert!(mask.iter().all(|&w| w == 0.));
                }
            }
        }
    }
}
