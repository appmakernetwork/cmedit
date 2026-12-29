//! Common resize limits for the live dialog and the raster worker.
type Dims = (usize, usize);
const MAX_AREA: usize = 40_000_000;

pub(crate) fn validate((old_w, old_h): Dims, (w, h): Dims) -> Result<(), &'static str> {
    if w == 0 || h == 0 {
        return Err("Enter positive whole numbers for width and height");
    }
    if w > 20_000 || h > 20_000 {
        return Err("Dimensions cannot exceed 20000 px per side");
    }
    if w > old_w.saturating_mul(8) || h > old_h.saturating_mul(8) {
        return Err("Cannot upscale more than 8×");
    }
    if old_w > w * 256 || old_h > h * 256 {
        return Err("Cannot downscale more than 256×");
    }
    if w * h > MAX_AREA {
        return Err("Exceeds the 40 megapixel limit");
    }
    Ok(())
}

/// Half-up rounding, including at aspect ratios too large for a float.
pub(crate) fn fit_aspect((w, h): Dims, by_width: bool, target: isize) -> Dims {
    let n = target.max(1) as usize;
    let other = |a: usize, b: usize| {
        let d = b.max(1) as u128;
        ((n as u128 * a.max(1) as u128 + d / 2) / d).clamp(1, isize::MAX as u128) as usize
    };
    if by_width {
        (n, other(h, w))
    } else {
        (other(w, h), n)
    }
}

pub(crate) fn percent((w, h): Dims, pct: f64) -> Dims {
    let scale = |n: usize| ((n.max(1) as f64 * pct / 100.).round() as usize).clamp(1, MAX_AREA);
    (scale(w), scale(h))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_aspect_and_percentage_never_emit_empty_axes() {
        assert_eq!(fit_aspect((2, 1), true, 3), (3, 2));
        assert_eq!(fit_aspect((0, 0), false, -1), (1, 1));
        assert_eq!(
            fit_aspect((1, 100), true, isize::MAX),
            (isize::MAX as usize, isize::MAX as usize)
        );
        assert_eq!(percent((80, 60), f64::NAN), (1, 1));
    }
    #[test]
    fn check_axes_and_area_before_allocating() {
        assert!(validate((2500, 1250), (8000, 5000)).is_ok());
        assert!(validate((2500, 1250), (8001, 5000)).is_err());
        assert!(validate((256, 1), (1, 1)).is_ok());
        assert!(validate((257, 1), (1, 1)).is_err());
        assert!(validate((2500, 1), (20001, 1)).is_err());
        assert!(validate((10, 1), (81, 1)).is_err());
    }
}
