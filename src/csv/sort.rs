//! Sort a whole column under one interpretation. A stray value makes
//! every row use the same fallback, so the comparison remains transitive.
use super::{Cell, Result, Table, unquote};
use crate::buffer::Buffer;
use std::{cmp::Ordering, ops::Range};

type Parser = fn(&str) -> Option<f64>;
const PARSERS: [Parser; 8] = [
    timestamp,
    iso_date,
    |s| local_date(s, false),
    |s| local_date(s, true),
    |s| time(s, true).map(f64::from),
    money,
    |s| numeric(s.strip_suffix('%')?.trim_end()),
    numeric,
];

fn digits(s: &str, min: usize, max: usize) -> Option<u32> {
    if !(min..=max).contains(&s.len()) || !s.as_bytes().iter().all(u8::is_ascii_digit) {
        return None;
    }
    s.parse().ok()
}

fn date(year: u32, month: u32, day: u32) -> Option<f64> {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    (year > 0 && (1..=days).contains(&day)).then_some(f64::from(year * 10000 + month * 100 + day))
}

fn iso_date(s: &str) -> Option<f64> {
    if s.len() != 10 {
        return None;
    }
    let (y, md) = s.split_once('-')?;
    let (m, d) = md.split_once('-')?;
    date(digits(y, 4, 4)?, digits(m, 2, 2)?, digits(d, 2, 2)?)
}

fn local_date(s: &str, month_first: bool) -> Option<f64> {
    if !(6..=10).contains(&s.len()) {
        return None;
    }
    let sep = s.chars().find(|c| matches!(c, '/' | '-' | '.'))?;
    let (a, tail) = s.split_once(sep)?;
    let (b, y) = tail.split_once(sep)?;
    let (m, d) = if month_first { (a, b) } else { (b, a) };
    let year = match y.len() {
        2 => {
            let n = digits(y, 2, 2)?;
            n + if n < 70 { 2000 } else { 1900 }
        }
        4 => digits(y, 4, 4)?,
        _ => return None,
    };
    date(year, digits(m, 1, 2)?, digits(d, 1, 2)?)
}

fn time(s: &str, clock: bool) -> Option<u32> {
    let (hour, tail) = s.split_once(':')?;
    let mut h = digits(hour, 1, 2)?;
    let (m, tail) = tail.split_at_checked(2)?;
    let minute = digits(m, 2, 2)?;
    let (second, suffix) = if let Some(seconds) = tail.strip_prefix(':') {
        let (s, rest) = seconds.split_at_checked(2)?;
        (digits(s, 2, 2)?, rest)
    } else {
        (0, tail)
    };
    if !suffix.is_empty() {
        if !clock || !(1..=12).contains(&h) {
            return None;
        }
        let suffix = suffix.trim();
        if suffix.eq_ignore_ascii_case("am") {
            h %= 12;
        } else if suffix.eq_ignore_ascii_case("pm") {
            h = h % 12 + 12;
        } else {
            return None;
        }
    }
    (h < 24 && minute < 60 && second < 60).then_some(h * 3600 + minute * 60 + second)
}

fn timestamp(s: &str) -> Option<f64> {
    let (day, rest) = s.split_at_checked(10)?;
    let clock = rest.strip_prefix(['T', ' '])?;
    let seconds = time(clock.strip_suffix('Z').unwrap_or(clock), false)?;
    Some(iso_date(day)? * 86400. + f64::from(seconds))
}

fn sign(s: &str) -> (f64, &str) {
    if let Some(n) = s.strip_prefix('-') {
        (-1., n)
    } else {
        (1., s.strip_prefix('+').unwrap_or(s))
    }
}

fn numeric(s: &str) -> Option<f64> {
    let (factor, unsigned) = sign(s);
    let integer = if let Some((whole, fraction)) = unsigned.split_once('.') {
        if fraction.is_empty() || !fraction.as_bytes().iter().all(u8::is_ascii_digit) {
            return None;
        }
        whole
    } else {
        unsigned
    };
    let mut parts = integer.split(',');
    let first = parts.next()?;
    if first.is_empty() || !first.as_bytes().iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n = if integer.contains(',') {
        if first.len() > 3
            || !parts.all(|g| g.len() == 3 && g.as_bytes().iter().all(u8::is_ascii_digit))
        {
            return None;
        }
        unsigned.replace(',', "").parse::<f64>().ok()?
    } else {
        unsigned.parse::<f64>().ok()?
    };
    Some(factor * n)
}

fn money(s: &str) -> Option<f64> {
    let negative = s.strip_prefix('(').and_then(|v| v.strip_suffix(')'));
    let (factor, value) = sign(negative.unwrap_or(s));
    let currency = |c| "$£€¥₩₹₽¢".contains(c);
    let core = value
        .strip_prefix(currency)
        .or_else(|| value.strip_suffix(currency))?;
    let amount = factor * numeric(core.trim())?;
    Some(if negative.is_some() { -amount } else { amount })
}

enum Key {
    Number(f64),
    Text(Range<u32>),
    Empty,
}

fn compare(a: &Key, b: &Key, text: &str, descending: bool) -> Ordering {
    use Key::*;
    let value = match (a, b) {
        (Empty, Empty) => return Ordering::Equal,
        (Empty, _) => return Ordering::Greater,
        (_, Empty) => return Ordering::Less,
        (Number(x), Number(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Number(_), _) => Ordering::Less,
        (_, Number(_)) => Ordering::Greater,
        (Text(x), Text(y)) => {
            text[x.start as usize..x.end as usize].cmp(&text[y.start as usize..y.end as usize])
        }
    };
    if descending { value.reverse() } else { value }
}

fn append(pool: &mut String, s: &str) -> Result<Range<u32>> {
    let start = pool.len();
    if start + s.len() > 128 * 1024 * 1024 {
        return Err("Table sort key limit exceeded");
    }
    pool.push_str(s);
    Ok(start as u32..pool.len() as u32)
}

/// One string pool instead of an allocation per row. Convert numeric
/// columns to compact keys before sorting, and release the original text.
pub(super) fn order(t: &Table, buf: &Buffer, first: usize) -> Result<(Vec<usize>, bool)> {
    let mut pool = String::new();
    let mut keys = Vec::with_capacity(t.rows() - first);
    for row in first..t.rows() {
        let source = t.row_text(buf, row);
        let value = unquote(t.raw(&source, Cell::new(row, t.current.col)));
        let s = value.trim();
        keys.push((
            row,
            if s.is_empty() {
                Key::Empty
            } else {
                Key::Text(append(&mut pool, s)?)
            },
        ));
    }
    let raw = |r: &Range<u32>| &pool[r.start as usize..r.end as usize];
    let parser = PARSERS.into_iter().find(|parse| {
        keys.iter().all(|(_, key)| match key {
            Key::Text(r) => parse(raw(r)).is_some(),
            _ => true,
        })
    });
    let mut folded = String::new();
    for (_, key) in &mut keys {
        if let Key::Text(r) = key {
            let s = raw(r);
            let value = if let Some(parse) = parser {
                parse(s)
            } else {
                s.parse::<f64>().ok().filter(|n| n.is_finite())
            };
            *key = if let Some(n) = value {
                Key::Number(n)
            } else {
                let mut range = append(&mut folded, s)?;
                if s.is_ascii() {
                    folded[range.start as usize..].make_ascii_lowercase();
                } else {
                    folded.truncate(range.start as usize);
                    for c in s.chars() {
                        match c {
                            'ß' | 'ẞ' => folded.push_str("ss"),
                            'ς' => folded.push('σ'),
                            _ => folded.extend(c.to_lowercase()),
                        }
                    }
                    if folded.len() > 128 * 1024 * 1024 {
                        return Err("Table sort key limit exceeded");
                    }
                    range.end = folded.len() as u32;
                }
                Key::Text(range)
            };
        }
    }
    drop(pool);
    let descending = keys
        .windows(2)
        .all(|pair| !compare(&pair[0].1, &pair[1].1, &folded, false).is_gt());
    keys.sort_by(|a, b| compare(&a.1, &b.1, &folded, descending));
    Ok((keys.into_iter().map(|(row, _)| row).collect(), descending))
}
