//! Parse WordprocessingML and DrawingML values before narrowing them to
//! editor indices or scene coordinates. One point is 1,280 layout units.
const LIMIT: i64 = 1 << 40;

pub(super) fn integer(text: &str) -> Option<i64> {
    const MAX: i64 = 1_000_000_000_000_000_000;
    let text = text.trim();
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    if digits.is_empty() {
        return None;
    }
    let mut value = 0i64;
    for digit in digits.bytes() {
        if !digit.is_ascii_digit() {
            return None;
        }
        if value < MAX {
            value = value
                .saturating_mul(10)
                .saturating_add(i64::from(digit - b'0'))
                .min(MAX);
        }
    }
    Some(if text.starts_with('-') { -value } else { value })
}

pub(super) fn grid(points: f64) -> i64 {
    if !points.is_finite() {
        return 0;
    }
    ((points * 1280.).round_ties_even() as i64).clamp(-LIMIT, LIMIT)
}
pub(super) fn points(units: i64) -> f64 {
    units as f64 / 1280.
}

/// Round a * b / c to nearest with ties towards positive infinity.
pub(super) fn scale(a: i64, b: i64, c: i64) -> i64 {
    if c == 0 {
        return 0;
    }
    let product = i128::from(a) * i128::from(b) * i128::from(c.signum());
    let d = i128::from(c).abs();
    (product + d / 2)
        .div_euclid(d)
        .clamp(-i128::from(LIMIT), i128::from(LIMIT)) as i64
}
fn decimal(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}
pub(super) fn universal(text: &str) -> Option<i64> {
    let text = text.trim();
    let (value, suffix) = text.split_at_checked(text.len().checked_sub(2)?)?;
    let factor = match suffix.to_ascii_lowercase().as_str() {
        "pt" => 1.,
        "in" => 72.,
        "cm" => 72. / 2.54,
        "mm" => 72. / 25.4,
        "pc" | "pi" => 12.,
        "px" => 0.75,
        _ => return None,
    };
    Some(grid(decimal(value)? * factor))
}
pub(super) fn measure(text: &str, per_point: f64) -> Option<f32> {
    let units = if let Some(n) = decimal(text) {
        grid(n / per_point)
    } else {
        universal(text)?
    };
    Some(points(units) as f32)
}
pub(super) fn emu(text: &str) -> Option<i64> {
    integer(text)
        .map(|n| scale(n, 64, 635))
        .or_else(|| universal(text))
}
pub(super) fn percent(text: &str, scale: i64) -> Option<i64> {
    let text = text.trim();
    match text.strip_suffix('%') {
        Some(p) => Some(
            (decimal(p)? * scale as f64)
                .clamp(-1e9, 1e9)
                .round_ties_even() as i64,
        ),
        None => integer(text),
    }
}
pub(super) fn angle(text: &str) -> f64 {
    let n = integer(text).unwrap_or_default() % 21_600_000;
    n as f64 * std::f64::consts::PI / 10_800_000.
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lengths_and_percentages_keep_their_own_scales() {
        for s in ["1 IN", "2.54cm", "25.4mm", "6pi", "6pc", "72pt", "96px"] {
            assert_eq!(universal(s), Some(92160));
            assert_eq!(measure(s, 2.), Some(72.));
            assert_eq!(emu(s), Some(92160));
        }
        assert_eq!(emu("1.5"), None);
        assert_eq!(measure("1.5", 20.), Some(0.075));
        assert_eq!(percent("12.5%", 1000), Some(12500));
        assert_eq!(percent("12.5%", 50), Some(625));
        for s in ["💧", "Inf", "NANpt", "999MiB", "4--", ""] {
            assert_eq!(measure(s, 20.), None);
        }
        assert_eq!(integer(&"9".repeat(100)), Some(1_000_000_000_000_000_000));
        assert_eq!(integer(&("9".repeat(100) + "x")), None);
        assert_eq!(scale(-7, 1, 2), -3);
        assert_eq!(scale(1, 1, 0), 0);
    }
}
