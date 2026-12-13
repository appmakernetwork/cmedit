//! Spreadsheet values, including the distinction between a missing cell
//! and an explicit empty string.
use std::{borrow::Cow, cmp::Ordering, sync::Arc};

pub(super) const TEXT_LIMIT: usize = 32_767;
pub(super) const VALUE: &str = "#VALUE!";
pub(super) const NUM: &str = "#NUM!";
pub(super) const DIV0: &str = "#DIV/0!";
pub(super) const REF: &str = "#REF!";
pub(super) const NA: &str = "#N/A";
pub(super) const CYCLE: &str = "#CYCLE!";

pub(super) type Answer<T> = Result<T, &'static str>;
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Num(f64),
    Text(Arc<str>),
    Bool(bool),
    Error(&'static str),
    Blank,
}

pub(super) fn number(text: &str) -> Option<f64> {
    let t = text.trim();
    if t.is_empty()
        || t.len() > 512
        || !t
            .as_bytes()
            .iter()
            .all(|&c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b'e' | b'E'))
    {
        return None;
    }
    t.parse().ok()
}

pub(super) fn show_number(n: f64) -> String {
    if !n.is_finite() {
        return NUM.into();
    }
    if n == 0. {
        return "0".into();
    }
    if n.fract() == 0. && n.abs() < 1e15 {
        return (n as i64).to_string();
    }
    if !(1e-10..1e15).contains(&n.abs()) {
        return format!("{n:.6e}");
    }
    format!("{n:.10}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

impl Value {
    pub(super) fn literal(t: &str) -> Self {
        if t.is_empty() {
            Self::Blank
        } else if let Some(n) = number(t) {
            Self::Num(n)
        } else if t.eq_ignore_ascii_case("true") {
            Self::Bool(true)
        } else if t.eq_ignore_ascii_case("false") {
            Self::Bool(false)
        } else {
            Self::Text(t.into())
        }
    }

    pub(super) fn numeric(n: f64) -> Answer<Self> {
        if n.is_finite() {
            Ok(Self::Num(n))
        } else {
            Err(NUM)
        }
    }

    pub(super) fn text(t: impl Into<Arc<str>>) -> Answer<Self> {
        let t = t.into();
        if t.chars().count() > TEXT_LIMIT {
            Err(VALUE)
        } else {
            Ok(Self::Text(t))
        }
    }

    pub(super) fn display(&self) -> Cow<'_, str> {
        match self {
            Self::Num(x) => Cow::Owned(show_number(*x)),
            Self::Bool(true) => "TRUE".into(),
            Self::Bool(false) => "FALSE".into(),
            Self::Text(s) => Cow::Borrowed(s),
            Self::Error(e) => Cow::Borrowed(e),
            Self::Blank => "".into(),
        }
    }
    pub(super) fn text_len(&self) -> usize {
        if let Self::Text(t) = self {
            t.chars().count()
        } else {
            0
        }
    }
    pub(super) fn check(&self) -> Answer<()> {
        if let Self::Error(e) = self {
            Err(e)
        } else {
            Ok(())
        }
    }
    pub(super) fn num(&self) -> Answer<f64> {
        match self {
            Self::Num(d) => Ok(*d),
            Self::Bool(b) => Ok(u8::from(*b) as f64),
            Self::Blank => Ok(0.),
            Self::Text(s) => number(s).ok_or(VALUE),
            Self::Error(e) => Err(e),
        }
    }
    pub(super) fn boolean(&self) -> Answer<bool> {
        match self {
            Self::Num(d) => Ok(*d != 0.),
            Self::Bool(b) => Ok(*b),
            Self::Blank => Ok(false),
            Self::Error(e) => Err(e),
            Self::Text(t) if t.trim().eq_ignore_ascii_case("TRUE") => Ok(true),
            Self::Text(t) if t.trim().eq_ignore_ascii_case("FALSE") => Ok(false),
            _ => Err(VALUE),
        }
    }
    pub(super) fn compare(&self, b: &Self) -> Ordering {
        use Value::*;
        match (self, b) {
            (Blank, Blank) => Ordering::Equal,
            (Blank, Text(t)) => "".cmp(t.as_ref()),
            (Blank, Bool(v)) => false.cmp(v),
            (Blank, Num(n)) => 0f64.partial_cmp(n).unwrap_or(Ordering::Greater),
            (_, Blank) => b.compare(self).reverse(),
            (Num(x), Num(y)) => x.partial_cmp(y).unwrap_or(Ordering::Greater),
            (Text(x), Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
            (Bool(x), Bool(y)) => x.cmp(y),
            _ => {
                let rank = |v: &Self| match v {
                    Num(_) | Blank => 0,
                    Text(_) => 1,
                    Bool(_) => 2,
                    Error(_) => 3,
                };
                rank(self).cmp(&rank(b))
            }
        }
    }

    pub(super) fn binary(&self, op: &str, b: &Self) -> Answer<Self> {
        match op {
            "&" => {
                self.check()?;
                b.check()?;
                let (x, y) = (self.display(), b.display());
                if x.chars().count() + y.chars().count() > TEXT_LIMIT {
                    return Err(VALUE);
                }
                Self::text(format!("{x}{y}"))
            }
            "=" | "<>" | "<" | ">" | "<=" | ">=" => {
                self.check()?;
                b.check()?;
                Ok(Self::Bool(test(op, self.compare(b))))
            }
            _ => {
                let (x, y) = (self.num()?, b.num()?);
                Self::numeric(match op {
                    "+" => x + y,
                    "-" => x - y,
                    "*" => x * y,
                    "/" if y == 0. => return Err(DIV0),
                    "/" => x / y,
                    "^" => x.powf(y),
                    _ => return Err(VALUE),
                })
            }
        }
    }
}

pub(super) fn test(op: &str, order: Ordering) -> bool {
    match op {
        "=" => order.is_eq(),
        "<>" => order.is_ne(),
        "<" => order.is_lt(),
        ">" => order.is_gt(),
        "<=" => order.is_le(),
        ">=" => order.is_ge(),
        _ => false,
    }
}
