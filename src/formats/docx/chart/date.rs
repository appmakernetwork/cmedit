//! Format common Excel date and time fields. Quoted and escaped text
//! is marked literal by the same tokenizer as ordinary number formats.
use std::fmt::Write;
pub(super) fn serial(tokens: &[(char, bool)], value: f64) -> Option<String> {
    let lower = |t: &(char, bool)| if t.1 { t.0.to_ascii_lowercase() } else { '\0' };
    if !tokens
        .iter()
        .any(|t| matches!(lower(t), 'y' | 'm' | 'd' | 'h' | 's'))
    {
        return None;
    }
    let v = value.clamp(0., 2958465.);
    let n = (v as i64).max(1);
    // Serial 60 is Excel's extra leap day. Like the original reader,
    // map it and serial 61 to 1 March rather than inventing a civil day.
    let days = n - 25569 + i64::from(n <= 60);
    let (year, month, day) = crate::calendar::civil_day(days);
    let sec = (v.fract() * 86400.).round_ties_even().min(86399.) as i64;
    let name = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ][month - 1];
    let weekday = [
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
    ][days.rem_euclid(7) as usize];
    let am_pm = |s: &[(char, bool)]| s.iter().take(5).map(lower).eq("am/pm".chars());
    let clock12 = tokens.windows(5).any(am_pm);
    let mut i = 0;
    let mut previous = '\0';
    let mut out = String::new();
    while i < tokens.len() && out.len() < 256 {
        if am_pm(&tokens[i..]) {
            out.push_str(if sec < 43200 { "AM" } else { "PM" });
            i += 5;
            continue;
        }
        let c = lower(&tokens[i]);
        if !matches!(c, 'y' | 'm' | 'd' | 'h' | 's') {
            out.push(tokens[i].0);
            i += 1;
            continue;
        }
        let k = tokens[i..].iter().take_while(|t| lower(t) == c).count();
        i += k;
        let next = tokens[i..]
            .iter()
            .map(lower)
            .find(|v| v.is_ascii_alphabetic());
        let num = match c {
            'y' if k <= 2 => Some(year % 100),
            'y' => Some(year),
            'm' if previous == 'h' || next == Some('s') => Some(sec / 60 % 60),
            'm' if k >= 3 => {
                out.push_str(if k == 3 {
                    &name[..3]
                } else if k == 5 {
                    &name[..1]
                } else {
                    name
                });
                None
            }
            'm' => Some(month as i64),
            'd' if k >= 3 => {
                out.push_str(if k == 3 { &weekday[..3] } else { weekday });
                None
            }
            'd' => Some(day),
            'h' if clock12 => Some((sec / 3600 + 11) % 12 + 1),
            'h' => Some(sec / 3600),
            _ => Some(sec % 60),
        };
        if let Some(num) = num {
            let width = if c == 'y' && k > 2 {
                4
            } else if k == 1 {
                1
            } else {
                2
            };
            let _ = write!(out, "{num:0width$}");
        }
        previous = c;
    }
    Some(super::bounded(&out, 256))
}
