//! Gregorian dates for terminal timestamps and Office serial dates.
pub(crate) fn civil_day(days_since_epoch: i64) -> (i64, usize, i64) {
    // Count March-based Gregorian years in a 400-year era.
    let z = days_since_epoch + 719468;
    let era = z.div_euclid(146097);
    let day = z.rem_euclid(146097);
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let doy = day - (year * 365 + year / 4 - year / 100);
    let m = (5 * doy + 2) / 153;
    let d = doy - (153 * m + 2) / 5 + 1;
    let m = if m < 10 { m + 3 } else { m - 9 };
    let year = year + era * 400 + i64::from(m <= 2);
    (year, m as usize, d)
}
