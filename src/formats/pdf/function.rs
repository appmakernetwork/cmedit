//! Bounded PDF colour functions. The calculator accepts only arithmetic,
//! stack and conditional operators. There are no executable names, loops,
//! file access, dictionary operations or PostScript interpreter.
use super::{Lexer, Pdf, object::Value};
pub(super) type Components = [f32; 16];
pub(super) struct Function {
    domain: Vec<f32>,
    range: Vec<f32>,
    kind: Kind,
}
enum Kind {
    Exponential(Vec<f32>, Vec<f32>, f32),
    Stitch(Vec<Function>, Vec<f32>, Vec<f32>),
    Sampled {
        sizes: Vec<usize>,
        encode: Vec<f32>,
        decode: Vec<f32>,
        bits: usize,
        data: Vec<u8>,
    },
    Calculator(Vec<Instruction>),
    Channels(Vec<Function>),
}
fn numbers(v: &Value, limit: usize) -> Vec<f32> {
    v.array()
        .iter()
        .take(limit)
        .filter_map(Value::num)
        .collect()
}
fn interval(r: &[f32], index: usize, default: (f32, f32)) -> (f32, f32) {
    let Some(&[a, b]) = r
        .get(2 * index..2 * index + 2)
        .and_then(|x| x.first_chunk::<2>())
    else {
        return default;
    };
    (a, b)
}
fn interp(x: f32, (a, b): (f32, f32), (y, z): (f32, f32)) -> f32 {
    if a == b {
        y
    } else {
        y + (z - y) * (x - a) / (b - a)
    }
}
impl Function {
    pub fn read(file: &Pdf, v: &Value, budget: &mut usize) -> Option<Self> {
        Self::parse(file, v, budget, &mut 256, 0)
    }
    fn parse(
        file: &Pdf,
        source: &Value,
        budget: &mut usize,
        fuel: &mut usize,
        depth: usize,
    ) -> Option<Self> {
        if depth > 12 || *fuel == 0 {
            return None;
        }
        *fuel -= 1;
        let v = file.resolve(source);
        let get = |key| file.field(v, key);
        let domain = numbers(get("Domain"), 32);
        let range = numbers(get("Range"), 32);
        let parts = |items: &[Value], budget: &mut usize, fuel: &mut usize| {
            items
                .iter()
                .take(64)
                .map(|p| Self::parse(file, p, budget, fuel, depth + 1))
                .collect::<Option<Vec<_>>>()
        };
        let kind = if let Value::Array(a) = v {
            if a.is_empty() {
                return None;
            }
            Kind::Channels(parts(a, budget, fuel)?)
        } else {
            match get("FunctionType").int()? {
                0 => {
                    let sizes: Vec<usize> = get("Size")
                        .array()
                        .iter()
                        .map(Value::int)
                        .take(7)
                        .collect::<Option<_>>()?;
                    let bits = get("BitsPerSample").int()?;
                    if sizes.is_empty()
                        || sizes.len() > 6
                        || sizes.iter().any(|&s| s == 0 || s > 1_048_576)
                        || !matches!(bits, 1 | 2 | 4 | 8 | 12 | 16 | 24 | 32)
                        || range.is_empty()
                    {
                        return None;
                    }
                    let data = file.stream(source.id()?, budget).ok()?.into_owned();
                    let needed = sizes
                        .iter()
                        .try_fold(range.len() / 2 * bits, |n, &x| n.checked_mul(x))?;
                    if needed > data.len() * 8 {
                        return None;
                    }
                    let encode = numbers(get("Encode"), 12);
                    let mut decode = numbers(get("Decode"), 32);
                    if decode.len() != range.len() {
                        decode.clone_from(&range)
                    }
                    Kind::Sampled {
                        sizes,
                        encode,
                        decode,
                        bits,
                        data,
                    }
                }
                2 => Kind::Exponential(
                    numbers(get("C0"), 16),
                    numbers(get("C1"), 16),
                    get("N").num().unwrap_or(1.),
                ),
                3 => {
                    let funcs = parts(get("Functions").array(), budget, fuel)?;
                    let bounds = numbers(get("Bounds"), 64);
                    if funcs.len() != bounds.len() + 1 {
                        return None;
                    }
                    Kind::Stitch(funcs, bounds, numbers(get("Encode"), 128))
                }
                4 => {
                    let data = file.stream(source.id()?, budget).ok()?;
                    if data.len() > 65536 {
                        return None;
                    }
                    let mut lex = Lexer::new(&data);
                    if lex.next()? != b"{" {
                        return None;
                    }
                    Kind::Calculator(instructions(&mut lex, &mut 512, 0)?)
                }
                _ => return None,
            }
        };
        Some(Self {
            domain,
            range,
            kind,
        })
    }
    pub fn cost(&self) -> usize {
        match &self.kind {
            Kind::Channels(fs) => fs.iter().map(Self::cost).sum(),
            Kind::Calculator(c) => weight(c),
            Kind::Stitch(f, ..) => f.iter().map(Self::cost).max().unwrap_or(1) + f.len(),
            Kind::Sampled { sizes, decode, .. } => decode.len() * (1 << sizes.len()),
            _ => 1,
        }
    }
    pub fn channels(&self) -> usize {
        match &self.kind {
            Kind::Channels(fs) => fs.iter().map(Self::channels).sum::<usize>().min(16),
            Kind::Exponential(lo, hi, _) => lo.len().max(hi.len()).max(1),
            Kind::Stitch(fs, ..) => fs.first().map_or(0, Self::channels),
            _ => self.range.len() / 2,
        }
    }
    pub fn eval<T: Copy + Into<f64>>(&self, input: &[T]) -> Components {
        let mut x = [0f64; 16];
        let mut out = [0f32; 16];
        for (i, &v) in input.iter().take(16).enumerate() {
            let (a, b) = interval(&self.domain, i, (f32::MIN, f32::MAX));
            let v = v.into();
            x[i] = if v.is_nan() { 0. } else { v }.clamp(a.min(b) as f64, a.max(b) as f64)
        }
        match &self.kind {
            Kind::Exponential(lo, hi, n) => {
                let t = x[0].powf(*n as f64);
                for (i, c) in out
                    .iter_mut()
                    .enumerate()
                    .take(lo.len().max(hi.len()).max(1))
                {
                    let a = lo.get(i).copied().unwrap_or(0.);
                    let b = hi.get(i).copied().unwrap_or(1.);
                    *c = (a as f64 + (b as f64 - a as f64) * t) as f32
                }
            }
            Kind::Stitch(fs, bounds, encode) => {
                let k = bounds.partition_point(|&v| v as f64 <= x[0]);
                let (a, b) = interval(&self.domain, 0, (0., 1.));
                let lo = if k == 0 { a } else { bounds[k - 1] };
                let hi = bounds.get(k).copied().unwrap_or(b);
                let (from, to) = interval(encode, k, (0., 1.));
                let t = if lo == hi {
                    0.
                } else {
                    (x[0] - lo as f64) / (hi as f64 - lo as f64)
                };
                out = fs[k].eval(&[from as f64 + (to as f64 - from as f64) * t]);
            }
            Kind::Channels(fs) => {
                let mut n = 0;
                for f in fs {
                    let take = f.channels().min(16 - n);
                    out[n..n + take].copy_from_slice(&f.eval(input)[..take]);
                    n += take;
                    if n == 16 {
                        break;
                    }
                }
            }
            Kind::Sampled {
                sizes,
                encode,
                decode,
                bits,
                data,
            } => {
                let count = decode.len() / 2;
                let mut frac = [0.; 6];
                let mut floors = [0; 6];
                for (i, &n) in sizes.iter().enumerate() {
                    let limit = (n - 1) as f32;
                    let p = interp(
                        x[i] as f32,
                        interval(&self.domain, i, (0., 1.)),
                        interval(encode, i, (0., limit)),
                    )
                    .clamp(0., limit);
                    floors[i] = (p as usize).min(n - 1);
                    frac[i] = p - p.floor();
                }
                let den = ((1u64 << *bits) - 1) as f32;
                for mask in 0..1 << sizes.len() {
                    let (mut index, mut weight, mut stride) = (0usize, 1., count);
                    for (i, &n) in sizes.iter().enumerate() {
                        let higher = mask & (1 << i) != 0;
                        let q = (floors[i] + usize::from(higher)).min(n - 1);
                        index += stride * q;
                        stride *= n;
                        weight *= if higher { frac[i] } else { 1. - frac[i] };
                    }
                    if weight == 0. {
                        continue;
                    }
                    for (j, c) in out.iter_mut().take(count).enumerate() {
                        let mut value = 0u32;
                        let start = (index + j) * bits;
                        for k in start..start + bits {
                            value = (value << 1) + u32::from((data[k / 8] >> (7 - k % 8)) & 1)
                        }
                        *c +=
                            weight * interp(value as f32, (0., den), interval(decode, j, (0., 1.)))
                    }
                }
            }
            Kind::Calculator(code) => {
                let mut stack = Stack::default();
                for &n in &x[..input.len().min(16)] {
                    let _ = stack.push(Item::Num(n as f32));
                }
                if stack.exec(code).is_some() {
                    let count = (self.range.len() / 2).min(stack.n);
                    for value in out[..count].iter_mut().rev() {
                        *value = stack.num().unwrap_or(0.)
                    }
                }
            }
        }
        for v in &mut out {
            if !v.is_finite() {
                *v = 0.;
            }
        }
        for (v, pair) in out.iter_mut().zip(self.range.as_chunks::<2>().0) {
            *v = v.clamp(pair[0].min(pair[1]), pair[0].max(pair[1]))
        }
        out
    }
}
enum Instruction {
    Num(f32),
    Proc(Vec<Instruction>),
    Op(Box<str>),
}
fn instructions(lex: &mut Lexer<'_>, left: &mut usize, depth: usize) -> Option<Vec<Instruction>> {
    if depth > 16 {
        return None;
    }
    let mut code = vec![];
    loop {
        let word = lex.next()?;
        *left = left.checked_sub(1)?;
        code.push(match word {
            b"}" => break,
            b"{" => Instruction::Proc(instructions(lex, left, depth + 1)?),
            b"true" => Instruction::Num(1.),
            b"false" => Instruction::Num(0.),
            s if s.len() <= 32 => {
                let op = std::str::from_utf8(s).ok()?;
                if let Ok(n) = op.parse::<f32>() {
                    if !n.is_finite() {
                        return None;
                    }
                    Instruction::Num(n)
                } else if let Some((radix, digits)) = op.split_once('#') {
                    let radix = radix.parse().ok()?;
                    if !(2..=36).contains(&radix) {
                        return None;
                    }
                    Instruction::Num(u32::from_str_radix(digits, radix).ok()? as f32)
                } else if matches!(
                    op,
                    "pop"
                        | "dup"
                        | "exch"
                        | "copy"
                        | "index"
                        | "roll"
                        | "if"
                        | "ifelse"
                        | "abs"
                        | "ceiling"
                        | "floor"
                        | "round"
                        | "truncate"
                        | "cvi"
                        | "cvr"
                        | "neg"
                        | "sqrt"
                        | "log"
                        | "ln"
                        | "sin"
                        | "cos"
                        | "not"
                        | "add"
                        | "sub"
                        | "mul"
                        | "div"
                        | "idiv"
                        | "mod"
                        | "exp"
                        | "atan"
                        | "and"
                        | "or"
                        | "xor"
                        | "bitshift"
                        | "eq"
                        | "ne"
                        | "gt"
                        | "ge"
                        | "lt"
                        | "le"
                ) {
                    Instruction::Op(op.into())
                } else {
                    return None;
                }
            }
            _ => return None,
        })
    }
    Some(code)
}
fn weight(code: &[Instruction]) -> usize {
    code.iter()
        .map(|op| {
            if let Instruction::Proc(c) = op {
                weight(c) + 1
            } else {
                1
            }
        })
        .sum()
}
#[derive(Clone, Copy)]
enum Item<'a> {
    Num(f32),
    Proc(&'a [Instruction]),
}
struct Stack<'a> {
    items: [Item<'a>; 64],
    n: usize,
    fuel: usize,
}
impl Default for Stack<'_> {
    fn default() -> Self {
        Self {
            items: [Item::Num(0.); 64],
            n: 0,
            fuel: 1024,
        }
    }
}
impl<'a> Stack<'a> {
    fn push(&mut self, v: Item<'a>) -> Option<()> {
        *self.items.get_mut(self.n)? = v;
        self.n += 1;
        Some(())
    }
    fn pop(&mut self) -> Option<Item<'a>> {
        self.n = self.n.checked_sub(1)?;
        Some(self.items[self.n])
    }
    fn num(&mut self) -> Option<f32> {
        if let Item::Num(v) = self.pop()? {
            Some(v)
        } else {
            None
        }
    }
    fn exec(&mut self, code: &'a [Instruction]) -> Option<()> {
        for item in code {
            self.fuel = self.fuel.checked_sub(1)?;
            let op = match item {
                Instruction::Proc(p) => {
                    self.push(Item::Proc(p))?;
                    continue;
                }
                Instruction::Num(v) => {
                    self.push(Item::Num(*v))?;
                    continue;
                }
                Instruction::Op(s) => s.as_ref(),
            };
            match op {
                "pop" => {
                    self.pop()?;
                    continue;
                }
                "dup" => {
                    self.push(self.items[self.n.checked_sub(1)?])?;
                    continue;
                }
                "exch" => {
                    self.items.swap(self.n.checked_sub(2)?, self.n - 1);
                    continue;
                }
                "copy" => {
                    let n = self.num()? as usize;
                    for i in self.n.checked_sub(n)?..self.n {
                        self.push(self.items[i])?
                    }
                    continue;
                }
                "index" => {
                    let n = self.num()? as usize;
                    self.push(self.items[self.n.checked_sub(n)?.checked_sub(1)?])?;
                    continue;
                }
                "roll" => {
                    let j = self.num()? as i32;
                    let n = self.num()? as usize;
                    if n == 0 || n > self.n {
                        return None;
                    }
                    self.items[self.n - n..self.n].rotate_right(j.rem_euclid(n as i32) as usize);
                    continue;
                }
                "if" | "ifelse" => {
                    let Item::Proc(last) = self.pop()? else {
                        return None;
                    };
                    let (a, b) = if op == "ifelse" {
                        let Item::Proc(p) = self.pop()? else {
                            return None;
                        };
                        (p, last)
                    } else {
                        (last, &[][..])
                    };
                    let condition = self.num()?;
                    self.exec(if condition != 0. { a } else { b })?;
                    continue;
                }
                _ => (),
            }
            let b = self.num()?;
            let result = match op {
                "abs" => b.abs(),
                "ceiling" => b.ceil(),
                "floor" => b.floor(),
                "round" => b.round(),
                "truncate" | "cvi" => b.trunc(),
                "cvr" => b,
                "neg" => -b,
                "sqrt" => b.sqrt(),
                "log" => b.log10(),
                "ln" => b.ln(),
                "sin" => b.to_radians().sin(),
                "cos" => b.to_radians().cos(),
                "not" => {
                    if b == 0. {
                        1.
                    } else {
                        0.
                    }
                }
                _ => {
                    let a = self.num()?;
                    let boolean = |v| u8::from(v) as f32;
                    match op {
                        "add" => a + b,
                        "sub" => a - b,
                        "mul" => a * b,
                        "div" => a / b,
                        "idiv" => (a / b).trunc(),
                        "mod" => a % b,
                        "exp" => a.powf(b),
                        "atan" => a.atan2(b).to_degrees().rem_euclid(360.),
                        "and" => ((a as i32) & (b as i32)) as f32,
                        "or" => ((a as i32) | (b as i32)) as f32,
                        "xor" => ((a as i32) ^ (b as i32)) as f32,
                        "bitshift" => {
                            if b >= 0. {
                                (a as i32).checked_shl(b as u32).unwrap_or(0) as f32
                            } else {
                                (a as u32).checked_shr((-b) as u32).unwrap_or(0) as f32
                            }
                        }
                        "eq" => boolean(a == b),
                        "ne" => boolean(a != b),
                        "gt" => boolean(a > b),
                        "ge" => boolean(a >= b),
                        "lt" => boolean(a < b),
                        "le" => boolean(a <= b),
                        _ => return None,
                    }
                }
            };
            self.push(Item::Num(if result.is_finite() { result } else { 0. }))?
        }
        Some(())
    }
}

#[cfg(test)]
#[path = "../../../tests/original/pdf_functions.rs"]
pub(crate) mod original_pdf_functions;
