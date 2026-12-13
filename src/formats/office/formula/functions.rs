//! Functions accepted by the viewer. IF, IFERROR and IFNA are evaluated
//! lazily by the instruction loop in mod.rs.
use super::{Arg, Eval, value::*};
use Arg::{Range, Scalar};
use Value::{Blank, Bool, Error, Num, Text};

pub(super) const FUNCTIONS: &[&str] = &[
    "SUM",
    "AVERAGE",
    "MIN",
    "MAX",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "PRODUCT",
    "MEDIAN",
    "SUMPRODUCT",
    "IF",
    "IFERROR",
    "IFNA",
    "AND",
    "OR",
    "NOT",
    "TRUE",
    "FALSE",
    "SUMIF",
    "COUNTIF",
    "AVERAGEIF",
    "ABS",
    "ROUND",
    "ROUNDUP",
    "ROUNDDOWN",
    "INT",
    "TRUNC",
    "MOD",
    "POWER",
    "SQRT",
    "SIGN",
    "EXP",
    "LN",
    "LOG10",
    "PI",
    "CEILING",
    "FLOOR",
    "LEN",
    "LEFT",
    "RIGHT",
    "MID",
    "UPPER",
    "LOWER",
    "TRIM",
    "CONCATENATE",
    "CONCAT",
    "REPT",
    "SUBSTITUTE",
    "TEXTJOIN",
    "VLOOKUP",
    "HLOOKUP",
    "INDEX",
    "MATCH",
    "ISBLANK",
    "ISNUMBER",
    "ISTEXT",
    "ISERROR",
    "N",
];

pub(super) fn apply(e: &mut Eval<'_>, name: &str, args: &[Arg]) -> Answer<Value> {
    let values = || args.iter().flat_map(|arg| arg.values(e));
    match name {
        "TRUE" => Ok(Bool(true)),
        "FALSE" => Ok(Bool(false)),
        "PI" => Ok(Num(std::f64::consts::PI)),
        "SUM" | "PRODUCT" | "MIN" | "MAX" | "AVERAGE" | "MEDIAN" => aggregate(e, name, args),
        "SUMPRODUCT" => sumproduct(e, args),
        "COUNT" | "COUNTBLANK" | "COUNTA" => Ok(Num(values()
            .filter(|v| match name {
                "COUNT" => matches!(v, Num(_)),
                "COUNTA" => *v != Blank,
                _ => *v == Blank,
            })
            .count() as f64)),
        "AND" | "OR" => {
            let mut result = name == "AND";
            let mut any = false;
            for v in values().filter(|v| *v != Blank) {
                any = true;
                if name == "AND" {
                    result &= v.boolean()?
                } else {
                    result |= v.boolean()?
                }
            }
            if any { Ok(Bool(result)) } else { Err(VALUE) }
        }
        "SUMIF" | "AVERAGEIF" | "COUNTIF" => conditional(e, name, args),
        "CONCATENATE" | "CONCAT" => concatenate(e, args, "", false),
        "TEXTJOIN" => match args {
            [Scalar(sep), Scalar(skip), rest @ ..] => {
                concatenate(e, rest, &sep.display(), skip.boolean().unwrap_or(true))
            }
            _ => Err(VALUE),
        },
        "INDEX" | "MATCH" | "HLOOKUP" | "VLOOKUP" => lookup(e, name, args),
        _ => {
            // Scalar functions consume scalar arguments first, followed
            // by the first value of each nonempty range.
            let args: Vec<_> = args
                .iter()
                .filter_map(|arg| match arg {
                    Scalar(v) => Some(v.clone()),
                    _ => None,
                })
                .chain(args.iter().filter_map(|arg| match arg {
                    Range(a) if a.len() > 0 => Some(e.get(a.first)),
                    _ => None,
                }))
                .take(5)
                .collect();
            let a = args.first().ok_or(VALUE)?;
            match name {
                "ISBLANK" => Ok(Bool(*a == Blank)),
                "ISNUMBER" => Ok(Bool(matches!(a, Num(_)))),
                "ISTEXT" => Ok(Bool(matches!(a, Text(_)))),
                "ISERROR" => Ok(Bool(matches!(a, Error(_)))),
                "N" => Ok(Num(a.num().unwrap_or(0.))),
                "NOT" => Ok(Bool(!a.boolean()?)),
                "LEN" => {
                    a.check()?;
                    Ok(Num(a.display().chars().count() as f64))
                }
                "UPPER" | "LOWER" | "MID" | "TRIM" | "LEFT" | "RIGHT" | "SUBSTITUTE" | "REPT" => {
                    text(name, &args)
                }
                _ => math(name, a, args.get(1)),
            }
        }
    }
}

fn math(name: &str, a: &Value, b: Option<&Value>) -> Answer<Value> {
    let x = a.num()?;
    Value::numeric(match name {
        "ABS" => x.abs(),
        "INT" => x.floor(),
        "TRUNC" => x.trunc(),
        "SIGN" if x == 0. => 0.,
        "SIGN" => x.signum(),
        "SQRT" => x.sqrt(),
        "EXP" => x.exp(),
        "LN" => x.ln(),
        "LOG10" => x.log(10.),
        "ROUND" | "ROUNDUP" | "ROUNDDOWN" => {
            let digits = b.map(Value::num).transpose()?.unwrap_or(0.).trunc();
            let p = 10f64.powf(digits);
            let n = x * p;
            let scaled = match name {
                "ROUNDUP" => n.abs().ceil().copysign(n),
                "ROUNDDOWN" => n.trunc(),
                _ => (n + 0.5f64.copysign(n)).trunc(),
            };
            scaled / p
        }
        _ => {
            let y = b.ok_or(VALUE)?.num()?;
            match name {
                "POWER" => x.powf(y),
                "CEILING" if y == 0. => 0.,
                "MOD" | "FLOOR" if y == 0. => return Err(DIV0),
                "MOD" => x - y * (x / y).floor(),
                "FLOOR" | "CEILING" if x > 0. && y < 0. => return Err(NUM),
                "FLOOR" => (x / y).floor() * y,
                "CEILING" => (x / y).ceil() * y,
                _ => return Err(VALUE),
            }
        }
    })
}

fn aggregate(e: &Eval<'_>, name: &str, args: &[Arg]) -> Answer<Value> {
    let mut samples = vec![];
    let mut result: f64 = if name == "PRODUCT" { 1. } else { 0. };
    let mut n = 0;
    let mut error = None;
    for arg in args {
        for v in arg.values(e) {
            let num = match v {
                Num(x) => x,
                Error(err) => {
                    error = Some(err);
                    break;
                }
                _ if matches!(arg, Range(_)) => continue,
                _ => match v.num() {
                    Ok(x) => x,
                    Err(err) => {
                        error = Some(err);
                        break;
                    }
                },
            };
            result = match name {
                "PRODUCT" => result * num,
                "MIN" | "MAX" if n == 0 => num,
                "MIN" => result.min(num),
                "MAX" => result.max(num),
                "MEDIAN" => {
                    samples.push(num);
                    0.
                }
                _ => result + num,
            };
            n += 1;
        }
    }
    if let Some(err) = error {
        return Err(err);
    }
    Value::numeric(match name {
        "AVERAGE" if n == 0 => return Err(DIV0),
        "AVERAGE" => result / n as f64,
        "MEDIAN" if n > 0 => {
            let (left, middle, _) = samples.select_nth_unstable_by(n / 2, f64::total_cmp);
            if n % 2 == 1 {
                *middle
            } else {
                (left.iter().copied().fold(f64::NEG_INFINITY, f64::max) + *middle) / 2.
            }
        }
        _ => result,
    })
}

fn sumproduct(e: &Eval<'_>, args: &[Arg]) -> Answer<Value> {
    let (first, rest) = args.split_first().ok_or(VALUE)?;
    let numeric = |v| match v {
        Num(x) => Some(x),
        _ => None,
    };
    let mut products: Vec<_> = first.values(e).filter_map(numeric).collect();
    for arg in rest {
        let mut values = arg.values(e).filter_map(numeric);
        for product in &mut products {
            *product *= values.next().ok_or(VALUE)?;
        }
        if values.next().is_some() {
            return Err(VALUE);
        }
    }
    Value::numeric(products.into_iter().sum())
}

fn concatenate(e: &Eval<'_>, args: &[Arg], sep: &str, skip: bool) -> Answer<Value> {
    let mut out = String::new();
    let mut length = 0;
    let mut first = true;
    let sep_len = sep.chars().count();
    for v in args.iter().flat_map(|arg| arg.values(e)) {
        if skip && v == Blank {
            continue;
        }
        let part = v.display();
        length += part.chars().count() + if first { 0 } else { sep_len };
        if length > TEXT_LIMIT {
            return Err(VALUE);
        }
        if !first {
            out.push_str(sep)
        }
        out.push_str(&part);
        first = false;
    }
    Value::text(out)
}

fn text(name: &str, args: &[Value]) -> Answer<Value> {
    let a = args[0].display();
    let s = match name {
        "UPPER" => a.to_uppercase(),
        "LOWER" => a.to_lowercase(),
        "TRIM" => a
            .split(crate::width::break_space)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        "LEFT" | "RIGHT" if args.len() <= 2 => {
            let n = args.get(1).map(Value::num).transpose()?.unwrap_or(1.) as usize;
            if name == "LEFT" {
                a.chars().take(n).collect()
            } else {
                a.chars()
                    .skip(a.chars().count().saturating_sub(n))
                    .collect()
            }
        }
        "MID" if args.len() == 3 => a
            .chars()
            .skip((args[1].num()? as usize).saturating_sub(1))
            .take(args[2].num()? as usize)
            .collect(),
        "REPT" if args.len() == 2 => {
            args[0].check()?;
            let n = args[1].num()?;
            if n < 0. {
                return Err(VALUE);
            }
            if a.is_empty() {
                return Value::text("");
            }
            if n > TEXT_LIMIT as f64 || a.chars().count() * n as usize > TEXT_LIMIT {
                return Err(VALUE);
            }
            a.repeat(n as usize)
        }
        "SUBSTITUTE" if matches!(args.len(), 3 | 4) => {
            let old = args[1].display();
            let new = args[2].display();
            let which = args.get(3).map(Value::num).transpose()?.map(|n| n as usize);
            if which == Some(0) {
                return Err(VALUE);
            }
            if old.is_empty() {
                return Value::text(a.as_ref());
            }
            if let Some(k) = which {
                let Some((i, _)) = a.match_indices(old.as_ref()).nth(k - 1) else {
                    return Value::text(a.as_ref());
                };
                if a.chars().count() + new.chars().count() > TEXT_LIMIT {
                    return Err(VALUE);
                }
                format!("{}{new}{}", &a[..i], &a[i + old.len()..])
            } else {
                let count = a.matches(old.as_ref()).count();
                let length = a.chars().count() - count * old.chars().count()
                    + count.saturating_mul(new.chars().count());
                if length > TEXT_LIMIT {
                    return Err(VALUE);
                }
                a.replace(old.as_ref(), &new)
            }
        }
        _ => return Err(VALUE),
    };
    Value::text(s)
}

fn lookup(e: &Eval<'_>, name: &str, args: &[Arg]) -> Answer<Value> {
    if name == "INDEX" {
        let [Range(area), rest @ ..] = args else {
            return Err(VALUE);
        };
        let (h, w) = (area.h, area.w);
        let mut at = [1i64, 1];
        let mut n = 0;
        for v in rest.iter().flat_map(|a| a.values(e)) {
            let d = v.num()?;
            if n < 2 {
                at[n] = d as i64
            }
            n += 1;
        }
        let [r, c] = match n {
            1 if h == 1 => [1, at[0]],
            1 if w == 1 => at,
            1 => return Err(REF),
            _ => [
                if h == 1 && at[0] == 0 { 1 } else { at[0] },
                if w == 1 && at[1] == 0 { 1 } else { at[1] },
            ],
        };
        if r < 1 || c < 1 || r > h as i64 || c > w as i64 {
            return Err(REF);
        }
        return Ok(e.get(area.key((r as usize - 1) * w + c as usize - 1)));
    }
    let [Scalar(needle), Range(area), rest @ ..] = args else {
        return Err(VALUE);
    };
    let head = |arg: &Arg| if arg.len() == 0 { Blank } else { arg.at(e, 0) };
    let (count, stride, offset, approx) = if name == "MATCH" {
        let approx = match rest.first() {
            Some(Scalar(v)) => v.num().unwrap_or(1.).trunc() != 0.,
            _ => true,
        };
        (area.len(), 1, 0, approx)
    } else {
        let index = head(rest.first().ok_or(VALUE)?).num().unwrap_or(0.) as usize;
        if index == 0 || area.len() == 0 {
            return Err(VALUE);
        }
        let approx = rest
            .get(1)
            .is_none_or(|a| head(a).boolean().unwrap_or(true));
        if name == "HLOOKUP" {
            if index > area.h {
                return Err(REF);
            }
            (area.w, 1, (index - 1) * area.w, approx)
        } else {
            if index > area.w {
                return Err(REF);
            }
            (area.h, area.w, index - 1, approx)
        }
    };
    let mut selected = None;
    for i in 0..count {
        if i.is_multiple_of(2048) && (e.stop)() {
            return Err(NUM);
        }
        let v = e.get(area.key(i * stride));
        let order = v.compare(needle);
        if order.is_eq() {
            selected = Some(i);
            break;
        }
        if approx && order.is_lt() && (name == "MATCH" || v != Blank) {
            selected = Some(i)
        }
    }
    let i = selected.ok_or(NA)?;
    if name == "MATCH" {
        Ok(Num((i + 1) as f64))
    } else {
        Ok(e.get(area.key(i * stride + offset)))
    }
}

fn conditional(e: &mut Eval<'_>, name: &str, args: &[Arg]) -> Answer<Value> {
    let (range, crit, values) = match args {
        [a, Scalar(c)] if name == "COUNTIF" || matches!(a, Range(_)) => (a, c, a),
        [a @ Range(_), Scalar(c), b @ Range(_)] if name != "COUNTIF" => (a, c, b),
        _ => return Err(VALUE),
    };
    let mut op = "=";
    let mut rhs = crit.clone();
    let mut pattern = None;
    if let Text(s) = crit {
        if let Some(prefix) = [">=", "<=", "<>", ">", "<", "="]
            .into_iter()
            .find(|op| s.starts_with(op))
        {
            op = prefix;
            let t = s[op.len()..].trim();
            rhs = number(t).map_or_else(|| Text(t.into()), Num);
        } else if s.contains(['*', '?']) {
            pattern = Some(s.to_lowercase().chars().collect::<Vec<_>>());
        }
    }
    let mut total = 0.;
    let mut n = 0;
    for i in 0..range.len().min(values.len()) {
        if i.is_multiple_of(2048) && (e.stop)() {
            return Err(NUM);
        }
        let v = range.at(e, i);
        let matched = if let Some(p) = &pattern {
            wildcard(e, p, &v.display().to_lowercase())?
        } else {
            test(op, v.compare(&rhs))
        };
        if matched {
            if name == "COUNTIF" {
                n += 1
            } else if let Num(d) = values.at(e, i) {
                total += d;
                n += 1
            }
        }
    }
    Value::numeric(match name {
        "COUNTIF" => n as f64,
        "AVERAGEIF" if n == 0 => return Err(DIV0),
        "AVERAGEIF" => total / n as f64,
        _ => total,
    })
}

/// Restart at the most recent star only. Charge retries to the same
/// workbook budget so a long near-match cannot force unbounded rescans.
fn wildcard(e: &mut Eval<'_>, pattern: &[char], text: &str) -> Answer<bool> {
    let mut p = 0;
    let mut chars = text.chars();
    let mut star = None;
    while let Some(ch) = chars.next() {
        if pattern.get(p) == Some(&'*') {
            while pattern.get(p) == Some(&'*') {
                p += 1
            }
            if p == pattern.len() {
                return Ok(true);
            }
            star = Some((p, chars.clone()));
        }
        if pattern.get(p).is_some_and(|&x| x == ch || x == '?') {
            p += 1;
        } else if let Some((restart, mark)) = &mut star {
            p = *restart;
            chars = mark.clone();
            mark.next();
        } else {
            return Ok(false);
        }
        e.steps += 1;
        if e.steps >= e.limit || e.steps.is_multiple_of(8192) && (e.stop)() {
            return Err(NUM);
        }
    }
    Ok(pattern[p..].iter().all(|&c| c == '*'))
}
